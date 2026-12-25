//! Following the game's depth picture: how far away each pixel is.
//!
//! Games throw it away or draw over it before a frame is shown, so it's copied
//! the moment the pass that drew it ends, in the game's own commands.

use ash::vk::{self, Handle};
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub struct ImageInfo {
    pub format: vk::Format,
    pub extent: vk::Extent2D,
    pub samples: vk::SampleCountFlags,
}

/// A pass that is being recorded and draws depth.
#[derive(Clone, Copy)]
pub struct Open {
    pub image: vk::Image,
    pub layout: vk::ImageLayout,
    pub area: vk::Extent2D,
    /// What the pass cleared depth to: 0 means near is 1 and far is 0.
    pub cleared: Option<f32>,
}

/// Our copy.
pub struct Copy {
    pub image: vk::Image,
    memory: vk::DeviceMemory,
    pub view: vk::ImageView,
    format: vk::Format,
    pub extent: vk::Extent2D,
    /// The part of it the game drew: less than all with dynamic resolution.
    pub area: vk::Extent2D,
    pub reversed: bool,
    /// Pictures shown since it was made.
    age: u32,
}

/// Of a render pass made ahead of time: its depth attachment.
#[derive(Clone, Copy)]
pub struct PassInfo {
    pub attachment: usize,
    /// The layout depth is in once the pass is over.
    pub after: vk::ImageLayout,
    pub clears: bool,
}

#[derive(Default)]
pub struct Depth {
    pub passes: HashMap<vk::RenderPass, PassInfo>,
    /// What each framebuffer draws to; empty if that's said on the spot.
    pub framebuffers: HashMap<vk::Framebuffer, Vec<vk::ImageView>>,
    pub images: HashMap<vk::Image, ImageInfo>,
    pub views: HashMap<vk::ImageView, vk::Image>,
    pub open: HashMap<vk::CommandBuffer, Open>,
    /// The window's size, once there is one to draw effects on.
    pub window: Option<vk::Extent2D>,
    /// Whether an effect in use needs depth.
    pub wanted: bool,
    copy: Option<Copy>,
    /// Copies of another size, until nothing can be using them.
    retired: Vec<Copy>,
    told: bool,
}

pub fn is_depth(f: vk::Format) -> bool {
    matches!(f, vk::Format::D16_UNORM | vk::Format::X8_D24_UNORM_PACK32 | vk::Format::D32_SFLOAT) || has_stencil(f)
}

fn has_stencil(f: vk::Format) -> bool {
    matches!(f, vk::Format::D16_UNORM_S8_UINT | vk::Format::D24_UNORM_S8_UINT | vk::Format::D32_SFLOAT_S8_UINT)
}

/// Where a drawn area this shape sits in the window, in pixels from the top:
/// across its whole width and down to the bottom, below a title bar if there
/// is one. None if it isn't the scene (shadow maps are square, for one).
pub fn top_of(window: vk::Extent2D, area: vk::Extent2D) -> Option<f32> {
    if area.width == 0 || area.width * 4 < window.width {
        return None;
    }
    let height = window.width as f32 * area.height as f32 / area.width as f32;
    // Dynamic resolution rounds to whole pixels.
    let slack = 2.0 + window.width as f32 / area.width as f32;
    let top = window.height as f32 - height;
    (-slack..=64.0).contains(&top).then_some(if top < slack { 0.0 } else { top })
}

fn layers(aspect: vk::ImageAspectFlags) -> vk::ImageSubresourceLayers {
    vk::ImageSubresourceLayers { aspect_mask: aspect, mip_level: 0, base_array_layer: 0, layer_count: 1 }
}

impl Depth {
    /// The copy, once the commands that fill it have surely run.
    pub fn current(&self) -> Option<&Copy> {
        self.copy.as_ref().filter(|c| c.age > 4)
    }

    /// A picture was shown.
    pub unsafe fn shown(&mut self, d: &ash::Device) {
        if let Some(c) = &mut self.copy {
            c.age = c.age.saturating_add(1);
        }
        for c in &mut self.retired {
            c.age += 1;
        }
        let (gone, kept) = std::mem::take(&mut self.retired).into_iter().partition(|c: &Copy| c.age > 240);
        self.retired = kept;
        for c in gone {
            unsafe { destroy(d, &c) }
        }
    }

    pub unsafe fn destroy(&mut self, d: &ash::Device) {
        for c in self.copy.take().into_iter().chain(self.retired.drain(..)) {
            unsafe { destroy(d, &c) }
        }
    }

    /// The pass on these commands has ended: copy the depth it drew, if it's
    /// the scene's.
    pub unsafe fn ended(&mut self, d: &ash::Device, memory: &vk::PhysicalDeviceMemoryProperties, c: vk::CommandBuffer) {
        let Some(pass) = self.open.remove(&c) else { return };
        let (true, Some(window), Some(&info)) = (self.wanted, self.window, self.images.get(&pass.image)) else { return };
        if top_of(window, pass.area).is_none() {
            return;
        }
        if info.samples != vk::SampleCountFlags::TYPE_1 {
            if !std::mem::replace(&mut self.told, true) {
                eprintln!("ruvai-fx: the scene is drawn anti-aliased; waiting for the depth the game makes from it");
            }
            return;
        }
        if self.copy.as_ref().is_none_or(|o| (o.format, o.extent) != (info.format, info.extent)) {
            match unsafe { make(d, memory, info) } {
                Ok(new) => {
                    if let Some(mut old) = self.copy.replace(new) {
                        old.age = 0;
                        self.retired.push(old);
                    }
                    eprintln!("ruvai-fx: depth found, {}x{} {:?}", info.extent.width, info.extent.height, info.format);
                }
                Err(e) => {
                    self.wanted = false;
                    eprintln!("ruvai-fx: no depth effects: {e}");
                    return;
                }
            }
        }
        let Some(copy) = &mut self.copy else { return };
        copy.area = pass.area;
        if let Some(clear) = pass.cleared {
            copy.reversed = clear < 0.5;
        }
        unsafe {
            use vk::{AccessFlags as A, ImageLayout as L, PipelineStageFlags as S};
            let mut aspect = vk::ImageAspectFlags::DEPTH;
            if has_stencil(info.format) {
                aspect |= vk::ImageAspectFlags::STENCIL;
            }
            let range = vk::ImageSubresourceRange { aspect_mask: aspect, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };
            let b = |image, from, to, src, dst| {
                vk::ImageMemoryBarrier::default()
                    .image(image)
                    .old_layout(from)
                    .new_layout(to)
                    .src_access_mask(src)
                    .dst_access_mask(dst)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .subresource_range(range)
            };
            let depth_use = A::DEPTH_STENCIL_ATTACHMENT_READ | A::DEPTH_STENCIL_ATTACHMENT_WRITE;
            d.cmd_pipeline_barrier(
                c,
                S::ALL_COMMANDS,
                S::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[
                    b(pass.image, pass.layout, L::TRANSFER_SRC_OPTIMAL, A::MEMORY_WRITE, A::TRANSFER_READ),
                    b(copy.image, L::UNDEFINED, L::TRANSFER_DST_OPTIMAL, A::TRANSFER_WRITE, A::TRANSFER_WRITE),
                ],
            );
            let whole = vk::ImageCopy::default()
                .src_subresource(layers(vk::ImageAspectFlags::DEPTH))
                .dst_subresource(layers(vk::ImageAspectFlags::DEPTH))
                .extent(info.extent.into());
            d.cmd_copy_image(c, pass.image, L::TRANSFER_SRC_OPTIMAL, copy.image, L::TRANSFER_DST_OPTIMAL, &[whole]);
            d.cmd_pipeline_barrier(
                c,
                S::TRANSFER,
                S::ALL_COMMANDS,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[
                    b(pass.image, L::TRANSFER_SRC_OPTIMAL, pass.layout, A::empty(), depth_use | A::SHADER_READ | A::TRANSFER_READ),
                    b(copy.image, L::TRANSFER_DST_OPTIMAL, L::SHADER_READ_ONLY_OPTIMAL, A::TRANSFER_WRITE, A::SHADER_READ),
                ],
            );
        }
    }
}

unsafe fn destroy(d: &ash::Device, c: &Copy) {
    unsafe {
        d.destroy_image_view(c.view, None);
        d.destroy_image(c.image, None);
        d.free_memory(c.memory, None);
    }
}

unsafe fn make(d: &ash::Device, memory: &vk::PhysicalDeviceMemoryProperties, info: ImageInfo) -> Result<Copy, String> {
    let mut c = Copy {
        image: vk::Image::null(),
        memory: vk::DeviceMemory::null(),
        view: vk::ImageView::null(),
        format: info.format,
        extent: info.extent,
        area: info.extent,
        reversed: true,
        age: 0,
    };
    let made = (|| unsafe {
        let image = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(info.format)
            .extent(info.extent.into())
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST);
        c.image = d.create_image(&image, None)?;
        c.memory = crate::effects::back(d, memory, c.image)?;
        let range = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::DEPTH, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };
        c.view = d.create_image_view(
            &vk::ImageViewCreateInfo::default().image(c.image).view_type(vk::ImageViewType::TYPE_2D).format(info.format).subresource_range(range),
            None,
        )?;
        Ok(())
    })();
    match made {
        Ok(()) => Ok(c),
        Err(e) => {
            let e: vk::Result = e;
            unsafe { destroy(d, &c) };
            Err(e.to_string())
        }
    }
}

/// Of an attachment's view and a pass's area, what to remember.
pub fn opened(depth: &Depth, view: vk::ImageView, layout: vk::ImageLayout, area: vk::Extent2D, cleared: Option<f32>) -> Option<Open> {
    if view.is_null() {
        return None;
    }
    depth.views.get(&view).map(|&image| Open { image, layout, area, cleared })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scene_is_told_from_other_passes() {
        let e = |width, height| vk::Extent2D { width, height };
        let window = e(1920, 1048);
        assert_eq!(top_of(window, e(1920, 1048)), Some(0.0));
        // Under a title bar, and at three quarters of the resolution.
        assert_eq!(top_of(window, e(1920, 1020)), Some(28.0));
        assert!(top_of(window, e(1440, 765)).is_some_and(|t| (t - 28.0).abs() < 1.0));
        // Shadow maps and little previews.
        assert_eq!(top_of(window, e(2048, 2048)), None);
        assert_eq!(top_of(window, e(256, 139)), None);
    }
}
