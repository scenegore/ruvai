//! Keeping menus and text out of the effects.
//!
//! The last thing Roblox draws is a pass that puts the finished 3D picture in
//! with a single triangle and then draws its menus over it. A copy taken
//! between the two shows the world alone: effects run on that, and wherever
//! the shown picture differs from it there's a menu, which stays as it was.

use ash::vk::{self, Handle};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq)]
pub struct ColourInfo {
    pub format: vk::Format,
    pub extent: vk::Extent2D,
}

/// How to carry on a pass that was stopped for the copy.
#[derive(Clone, Copy)]
pub enum Resume {
    Pass { again: vk::RenderPass, framebuffer: vk::Framebuffer, after: vk::ImageLayout },
    Rendering { view: vk::ImageView, layout: vk::ImageLayout, store: vk::AttachmentStoreOp },
}

#[derive(Clone, Copy)]
pub struct Armed {
    pub image: vk::Image,
    pub area: vk::Rect2D,
    pub resume: Resume,
}

struct Copy {
    image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
    info: ColourInfo,
    /// Holds the world of the picture last drawn to that image.
    ready: bool,
    age: u32,
}

/// The world without menus, for a picture about to be shown.
pub struct World {
    pub view: vk::ImageView,
    pub extent: vk::Extent2D,
}

#[derive(Default)]
pub struct Hud {
    pub images: HashMap<vk::Image, ColourInfo>,
    pub views: HashMap<vk::ImageView, vk::Image>,
    /// Passes that could be the last one: the same pass, but carrying on with
    /// what's there, and the layout it ends in.
    pub passes: HashMap<vk::RenderPass, (vk::RenderPass, vk::ImageLayout)>,
    pub framebuffers: HashMap<vk::Framebuffer, vk::ImageView>,
    pub armed: HashMap<vk::CommandBuffer, Armed>,
    /// The swapchain's own images.
    pub window: HashSet<vk::Image>,
    pub size: Option<vk::Extent2D>,
    /// Images whose content goes to the window, maybe by way of others, and
    /// what each of those and the window's was last filled from.
    sources: HashSet<vk::Image>,
    from: HashMap<vk::Image, vk::Image>,
    copies: HashMap<vk::Image, Copy>,
    retired: Vec<Copy>,
    pub wanted: bool,
    told: bool,
}

thread_local! {
    /// The commands this thread is recording a last pass on, waiting for its
    /// first draw. Lets every other draw go by without a lock.
    pub static WAITING: Cell<u64> = const { Cell::new(0) };
}

impl Hud {
    /// A pass is starting. Wait for its first draw if it's the one that ends
    /// in the window.
    pub fn arm(&mut self, c: vk::CommandBuffer, view: vk::ImageView, area: vk::Rect2D, resume: Resume) -> bool {
        WAITING.set(0);
        let Some(&image) = self.views.get(&view) else { return false };
        let shown = self.window.contains(&image) || self.sources.contains(&image);
        let whole = self.images.get(&image).is_some_and(|i| i.extent == area.extent) && area.offset == vk::Offset2D::default();
        if !shown || !whole {
            return false;
        }
        // What was copied belongs to the picture before.
        if let Some(copy) = self.copies.get_mut(&image) {
            copy.ready = false;
        }
        if !self.wanted {
            return false;
        }
        self.armed.insert(c, Armed { image, area, resume });
        WAITING.set(c.as_raw());
        true
    }

    /// The game fills `to` from `from`.
    pub fn filled(&mut self, from: vk::Image, to: vk::Image) {
        if from == to || !(self.window.contains(&to) || self.sources.contains(&to)) {
            return;
        }
        // Title bars and the like are copied in beside the scene.
        let (Some(window), Some(info)) = (self.size, self.images.get(&from)) else { return };
        if info.extent.width == window.width && crate::depth::top_of(window, info.extent).is_some() {
            self.sources.insert(from);
            self.from.insert(to, from);
        }
    }

    /// The world behind the menus of this window image, if there's a copy.
    pub fn world(&self, shown: vk::Image) -> Option<World> {
        let of = |i: &vk::Image| self.copies.get(i).filter(|c| c.ready && c.age > 4);
        let mut image = shown;
        let mut hops = 0;
        let copy = loop {
            if let Some(c) = of(&image) {
                break c;
            }
            image = *self.from.get(&image)?;
            hops += 1;
            if hops > 4 {
                return None;
            }
        };
        Some(World { view: copy.view, extent: copy.info.extent })
    }

    pub unsafe fn shown(&mut self, d: &ash::Device) {
        for c in self.copies.values_mut().chain(&mut self.retired) {
            c.age = c.age.saturating_add(1);
        }
        let (gone, kept) = std::mem::take(&mut self.retired).into_iter().partition(|c: &Copy| c.age > 240);
        self.retired = kept;
        for c in gone {
            unsafe { destroy(d, &c) }
        }
    }

    pub fn forget(&mut self, image: vk::Image) {
        self.images.remove(&image);
        self.window.remove(&image);
        self.sources.remove(&image);
        self.from.retain(|to, from| *to != image && *from != image);
        if let Some(mut c) = self.copies.remove(&image) {
            c.age = 0;
            self.retired.push(c);
        }
    }

    pub unsafe fn destroy(&mut self, d: &ash::Device) {
        for c in self.copies.drain().map(|(_, c)| c).chain(self.retired.drain(..)) {
            unsafe { destroy(d, &c) }
        }
        for (_, (again, _)) in self.passes.drain() {
            unsafe { d.destroy_render_pass(again, None) }
        }
    }

    /// The pass is stopped: copy what it has drawn. `layout` is the one its
    /// image is in now, and in again after.
    pub unsafe fn copy(&mut self, d: &ash::Device, memory: &vk::PhysicalDeviceMemoryProperties, c: vk::CommandBuffer, image: vk::Image, layout: vk::ImageLayout) {
        let Some(&info) = self.images.get(&image) else { return };
        if self.copies.get(&image).is_none_or(|o| o.info != info) {
            match unsafe { make(d, memory, info) } {
                Ok(new) => {
                    if let Some(mut old) = self.copies.insert(image, new) {
                        old.age = 0;
                        self.retired.push(old);
                    }
                    if !std::mem::replace(&mut self.told, true) {
                        eprintln!("ruvai-fx: menus found, {}x{} {:?}", info.extent.width, info.extent.height, info.format);
                    }
                }
                Err(e) => {
                    self.wanted = false;
                    eprintln!("ruvai-fx: effects will cover menus too: {e}");
                    return;
                }
            }
        }
        let Some(copy) = self.copies.get_mut(&image) else { return };
        copy.ready = true;
        use vk::{AccessFlags as A, ImageLayout as L, PipelineStageFlags as S};
        let range = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };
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
        let layer = vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 };
        let whole = vk::ImageCopy::default().src_subresource(layer).dst_subresource(layer).extent(info.extent.into());
        unsafe {
            d.cmd_pipeline_barrier(
                c,
                S::ALL_COMMANDS,
                S::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[
                    b(image, layout, L::TRANSFER_SRC_OPTIMAL, A::MEMORY_WRITE, A::TRANSFER_READ),
                    b(copy.image, L::UNDEFINED, L::TRANSFER_DST_OPTIMAL, A::TRANSFER_WRITE, A::TRANSFER_WRITE),
                ],
            );
            d.cmd_copy_image(c, image, L::TRANSFER_SRC_OPTIMAL, copy.image, L::TRANSFER_DST_OPTIMAL, &[whole]);
            d.cmd_pipeline_barrier(
                c,
                S::TRANSFER,
                S::ALL_COMMANDS,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[
                    b(image, L::TRANSFER_SRC_OPTIMAL, layout, A::empty(), A::COLOR_ATTACHMENT_READ | A::COLOR_ATTACHMENT_WRITE),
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

unsafe fn make(d: &ash::Device, memory: &vk::PhysicalDeviceMemoryProperties, info: ColourInfo) -> Result<Copy, vk::Result> {
    let mut c = Copy { image: vk::Image::null(), memory: vk::DeviceMemory::null(), view: vk::ImageView::null(), info, ready: false, age: 0 };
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
        let range = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };
        let view = vk::ImageViewCreateInfo::default().image(c.image).view_type(vk::ImageViewType::TYPE_2D).format(info.format).subresource_range(range);
        c.view = d.create_image_view(&view, None)?;
        Ok(())
    })();
    match made {
        Ok(()) => Ok(c),
        Err(e) => {
            unsafe { destroy(d, &c) };
            Err(e)
        }
    }
}
