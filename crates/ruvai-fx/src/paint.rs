//! Drawing the menu's shapes over the finished picture.

use crate::effects::{Target, back, kind, spirv};
use crate::overlay::Drawing;
use ash::vk::{self, Handle};
use egui::TextureId;
use std::collections::HashMap;

fn failed(what: &'static str) -> impl Fn(vk::Result) -> String {
    move |e| format!("{what}: {e}")
}

struct Buffer {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    at: *mut u8,
    size: u64,
}

struct Tex {
    /// All of it, as patches are sent for parts.
    pixels: egui::ColorImage,
    image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
    set: vk::DescriptorSet,
}

enum Trash {
    Buffer(Buffer),
    Tex(Tex),
}

pub struct Painter {
    srgb: bool,
    extent: vk::Extent2D,
    memory: vk::PhysicalDeviceMemoryProperties,
    pub render_pass: vk::RenderPass,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
    sampler: vk::Sampler,
    pool: vk::DescriptorPool,
    textures: HashMap<TextureId, Tex>,
    /// One for each picture of the swapchain, whose fence was waited for.
    buffers: Vec<Option<Buffer>>,
    /// Replaced things, which pictures under way may still use (a bit for
    /// each), and for how many frames they've waited.
    trash: Vec<(Trash, u64, u32)>,
    /// The pictures drawn on so far, a bit for each.
    used: u64,
}

// Mapped memory, used by whoever holds the swapchain's lock.
unsafe impl Send for Painter {}

const ALL: vk::ImageSubresourceRange = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };
/// One in use, and replaced ones for a few frames.
const SETS: u32 = 256;
const STRIDE: usize = size_of::<egui::epaint::Vertex>();
const STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(vk::ShaderStageFlags::VERTEX.as_raw() | vk::ShaderStageFlags::FRAGMENT.as_raw());

impl Painter {
    pub unsafe fn new(d: &ash::Device, memory: &vk::PhysicalDeviceMemoryProperties, target: Target, frames: usize) -> Result<Self, String> {
        let mut p = Self {
            srgb: target.srgb,
            extent: target.extent,
            memory: *memory,
            render_pass: Default::default(),
            set_layout: Default::default(),
            layout: Default::default(),
            pipeline: Default::default(),
            sampler: Default::default(),
            pool: Default::default(),
            textures: HashMap::new(),
            buffers: (0..frames).map(|_| None).collect(),
            trash: vec![],
            used: 0,
        };
        match unsafe { p.build(d, target) } {
            Ok(()) => Ok(p),
            Err(e) => {
                unsafe { p.destroy(d) };
                Err(e)
            }
        }
    }

    unsafe fn build(&mut self, d: &ash::Device, target: Target) -> Result<(), String> {
        use vk::DescriptorType as D;
        unsafe {
            let l = vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL;
            let a = [vk::AttachmentDescription::default()
                .format(target.format)
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(vk::AttachmentLoadOp::LOAD)
                .store_op(vk::AttachmentStoreOp::STORE)
                .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                .initial_layout(l)
                .final_layout(l)];
            let r = [vk::AttachmentReference { attachment: 0, layout: l }];
            let s = [vk::SubpassDescription::default().color_attachments(&r)];
            self.render_pass = d.create_render_pass(&vk::RenderPassCreateInfo::default().attachments(&a).subpasses(&s), None).map_err(failed("render pass"))?;
            let clamp = vk::SamplerAddressMode::CLAMP_TO_EDGE;
            let info = vk::SamplerCreateInfo::default().mag_filter(vk::Filter::LINEAR).min_filter(vk::Filter::LINEAR).address_mode_u(clamp).address_mode_v(clamp).address_mode_w(clamp);
            self.sampler = d.create_sampler(&info, None).map_err(failed("sampler"))?;
            let b = [(0, D::SAMPLED_IMAGE), (1, D::SAMPLER)].map(|(n, t)| vk::DescriptorSetLayoutBinding::default().binding(n).descriptor_type(t).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT));
            self.set_layout = d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&b), None).map_err(failed("set layout"))?;
            let sizes = [D::SAMPLED_IMAGE, D::SAMPLER].map(|ty| vk::DescriptorPoolSize { ty, descriptor_count: SETS });
            let info = vk::DescriptorPoolCreateInfo::default().flags(vk::DescriptorPoolCreateFlags::FREE_DESCRIPTOR_SET).max_sets(SETS).pool_sizes(&sizes);
            self.pool = d.create_descriptor_pool(&info, None).map_err(failed("descriptor pool"))?;
            let layouts = [self.set_layout];
            let push = [vk::PushConstantRange { stage_flags: STAGES, offset: 0, size: 16 }];
            self.layout = d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts).push_constant_ranges(&push), None).map_err(failed("pipeline layout"))?;
            self.pipeline = self.make_pipeline(d)?;
        }
        Ok(())
    }

    unsafe fn make_pipeline(&self, d: &ash::Device) -> Result<vk::Pipeline, String> {
        let code = spirv(include_str!("shaders/menu.wgsl"))?;
        unsafe {
            let module = d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&code), None).map_err(failed("shader"))?;
            let stage = |s, name| vk::PipelineShaderStageCreateInfo::default().stage(s).module(module).name(name);
            let stages = [stage(vk::ShaderStageFlags::VERTEX, c"vertex"), stage(vk::ShaderStageFlags::FRAGMENT, c"fragment")];
            let bind = [vk::VertexInputBindingDescription { binding: 0, stride: STRIDE as u32, input_rate: vk::VertexInputRate::VERTEX }];
            let part = |location, format, offset: usize| vk::VertexInputAttributeDescription { location, binding: 0, format, offset: offset as u32 };
            use egui::epaint::Vertex;
            let parts = [
                part(0, vk::Format::R32G32_SFLOAT, std::mem::offset_of!(Vertex, pos)),
                part(1, vk::Format::R32G32_SFLOAT, std::mem::offset_of!(Vertex, uv)),
                part(2, vk::Format::R8G8B8A8_UNORM, std::mem::offset_of!(Vertex, color)),
            ];
            let vertex = vk::PipelineVertexInputStateCreateInfo::default().vertex_binding_descriptions(&bind).vertex_attribute_descriptions(&parts);
            let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
            let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
            let raster = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0);
            let samples = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
            // Colours come multiplied by their alpha.
            let over = [vk::PipelineColorBlendAttachmentState::default()
                .color_write_mask(vk::ColorComponentFlags::RGBA)
                .blend_enable(true)
                .src_color_blend_factor(vk::BlendFactor::ONE)
                .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .src_alpha_blend_factor(vk::BlendFactor::ONE)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)];
            let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&over);
            let dynamic = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
            let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic);
            let info = vk::GraphicsPipelineCreateInfo::default()
                .stages(&stages)
                .vertex_input_state(&vertex)
                .input_assembly_state(&assembly)
                .viewport_state(&viewport)
                .rasterization_state(&raster)
                .multisample_state(&samples)
                .color_blend_state(&blend)
                .dynamic_state(&dynamic)
                .layout(self.layout)
                .render_pass(self.render_pass);
            let made = d.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None);
            d.destroy_shader_module(module, None);
            made.map(|p| p[0]).map_err(|(_, e)| format!("pipeline: {e}"))
        }
    }

    unsafe fn buffer(&self, d: &ash::Device, size: u64, usage: vk::BufferUsageFlags) -> Result<Buffer, String> {
        unsafe {
            let buffer = d.create_buffer(&vk::BufferCreateInfo::default().size(size).usage(usage), None).map_err(failed("buffer"))?;
            let needs = d.get_buffer_memory_requirements(buffer);
            let want = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
            let made = kind(&self.memory, needs.memory_type_bits, want)
                .ok_or(vk::Result::ERROR_OUT_OF_HOST_MEMORY)
                .and_then(|k| d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(needs.size).memory_type_index(k), None));
            let memory = made.map_err(|e| {
                d.destroy_buffer(buffer, None);
                format!("memory: {e}")
            })?;
            match d.bind_buffer_memory(buffer, memory, 0).and_then(|()| d.map_memory(memory, 0, vk::WHOLE_SIZE, Default::default())) {
                Ok(at) => Ok(Buffer { buffer, memory, at: at.cast(), size }),
                Err(e) => {
                    d.destroy_buffer(buffer, None);
                    d.free_memory(memory, None);
                    Err(format!("memory: {e}"))
                }
            }
        }
    }

    unsafe fn throw(&self, d: &ash::Device, t: &Trash) {
        unsafe {
            match t {
                Trash::Buffer(b) => {
                    d.destroy_buffer(b.buffer, None);
                    d.free_memory(b.memory, None);
                }
                Trash::Tex(t) => {
                    if !t.set.is_null() {
                        let _ = d.free_descriptor_sets(self.pool, &[t.set]);
                    }
                    d.destroy_image_view(t.view, None);
                    d.destroy_image(t.image, None);
                    d.free_memory(t.memory, None);
                }
            }
        }
    }

    /// Send a texture whole. It's made anew: a frame before may still read
    /// the old one, and this only happens as new letters turn up.
    unsafe fn upload(&mut self, d: &ash::Device, c: vk::CommandBuffer, id: TextureId, pixels: egui::ColorImage) -> Result<(), String> {
        let [w, h] = pixels.resolution();
        let extent = vk::Extent3D { width: w as u32, height: h as u32, depth: 1 };
        let mut t = Tex { pixels, image: Default::default(), memory: Default::default(), view: Default::default(), set: Default::default() };
        let made = (|| unsafe {
            let info = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(vk::Format::R8G8B8A8_UNORM)
                .extent(extent)
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST);
            t.image = d.create_image(&info, None).map_err(failed("image"))?;
            t.memory = back(d, &self.memory, t.image).map_err(failed("memory"))?;
            let info = vk::ImageViewCreateInfo::default().image(t.image).view_type(vk::ImageViewType::TYPE_2D).format(vk::Format::R8G8B8A8_UNORM).subresource_range(ALL);
            t.view = d.create_image_view(&info, None).map_err(failed("view"))?;
            let layouts = [self.set_layout];
            t.set = d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(self.pool).set_layouts(&layouts)).map_err(failed("descriptor set"))?[0];
            let image = [vk::DescriptorImageInfo::default().image_view(t.view).image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
            let sampler = [vk::DescriptorImageInfo::default().sampler(self.sampler)];
            let write = |n, ty| vk::WriteDescriptorSet::default().dst_set(t.set).dst_binding(n).descriptor_type(ty);
            d.update_descriptor_sets(&[write(0, vk::DescriptorType::SAMPLED_IMAGE).image_info(&image), write(1, vk::DescriptorType::SAMPLER).image_info(&sampler)], &[]);
            let b = self.buffer(d, (w * h * 4) as u64, vk::BufferUsageFlags::TRANSFER_SRC)?;
            std::ptr::copy_nonoverlapping(t.pixels.pixels().as_ptr().cast::<u8>(), b.at, w * h * 4);
            Ok(b)
        })();
        let b = match made {
            Ok(b) => b,
            Err(e) => {
                unsafe { self.throw(d, &Trash::Tex(t)) };
                return Err(e);
            }
        };
        use vk::{AccessFlags as A, ImageLayout as L, PipelineStageFlags as S};
        let turn = |from: (S, A, L), to: (S, A, L)| {
            let b = vk::ImageMemoryBarrier::default().image(t.image).src_access_mask(from.1).old_layout(from.2).dst_access_mask(to.1).new_layout(to.2).subresource_range(ALL);
            unsafe { d.cmd_pipeline_barrier(c, from.0, to.0, vk::DependencyFlags::empty(), &[], &[], &[b]) };
        };
        let to = (S::TRANSFER, A::TRANSFER_WRITE, L::TRANSFER_DST_OPTIMAL);
        turn((S::TOP_OF_PIPE, A::empty(), L::UNDEFINED), to);
        let layer = vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 };
        unsafe { d.cmd_copy_buffer_to_image(c, b.buffer, t.image, L::TRANSFER_DST_OPTIMAL, &[vk::BufferImageCopy::default().image_subresource(layer).image_extent(extent)]) };
        turn(to, (S::FRAGMENT_SHADER, A::SHADER_READ, L::SHADER_READ_ONLY_OPTIMAL));
        self.trash.push((Trash::Buffer(b), self.used, 0));
        if let Some(old) = self.textures.insert(id, t) {
            self.trash.push((Trash::Tex(old), self.used, 0));
        }
        Ok(())
    }

    /// Record the menu over a picture that's being drawn to.
    pub unsafe fn record(&mut self, d: &ash::Device, c: vk::CommandBuffer, frame: usize, framebuffer: vk::Framebuffer, mut menu: Drawing) -> Result<(), String> {
        // The card is done with what this picture's last frame used. When it's
        // done with every frame that was under way, a thing can go.
        let slot = 1u64 << (frame % 64);
        self.used |= slot;
        for t in &mut self.trash {
            t.1 &= !slot;
            t.2 += 1;
        }
        // A picture may never come round again; after so long it doesn't count.
        let (gone, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.trash).into_iter().partition(|t| t.1 == 0 || t.2 > 240);
        self.trash = keep;
        gone.iter().for_each(|t| unsafe { self.throw(d, &t.0) });

        for (id, deltas) in std::mem::take(&mut menu.textures.set) {
            let mut now = self.textures.get(&id).map(|t| t.pixels.clone());
            for delta in deltas {
                let egui::ImageData::Color(part) = &delta.image;
                match (delta.pos, &mut now) {
                    (None, _) => now = Some((**part).clone()),
                    (Some([x, y]), Some(whole)) => {
                        for row in 0..part.resolution()[1] {
                            let to = (y + row) * whole.resolution()[0] + x;
                            let from = row * part.resolution()[0];
                            whole.pixels_mut()[to..to + part.resolution()[0]].copy_from_slice(&part.pixels()[from..from + part.resolution()[0]]);
                        }
                    }
                    _ => {}
                }
            }
            if let Some(now) = now.filter(|n| n.resolution()[0] > 0 && n.resolution()[1] > 0) {
                unsafe { self.upload(d, c, id, now)? };
            }
        }

        // Every mesh's corners, then every mesh's order of them.
        let meshes: Vec<_> = menu
            .shapes
            .iter()
            .filter_map(|s| match &s.primitive {
                egui::epaint::Primitive::Mesh(m) if !m.indices.is_empty() => Some((s.clip_rect, m)),
                _ => None,
            })
            .collect();
        let corners: usize = meshes.iter().map(|m| m.1.vertices.len()).sum();
        let order: usize = meshes.iter().map(|m| m.1.indices.len()).sum();
        let need = (corners * STRIDE + order * 4) as u64;
        if need > 0 {
            if self.buffers[frame].as_ref().is_none_or(|b| b.size < need) {
                let made = unsafe { self.buffer(d, need.next_power_of_two().max(1 << 16), vk::BufferUsageFlags::VERTEX_BUFFER | vk::BufferUsageFlags::INDEX_BUFFER)? };
                if let Some(old) = self.buffers[frame].replace(made) {
                    self.trash.push((Trash::Buffer(old), self.used, 0));
                }
            }
            let b = self.buffers[frame].as_ref().unwrap();
            use vk::{AccessFlags as A, PipelineStageFlags as S};
            unsafe {
                // After the pass that drew the picture.
                let after = vk::MemoryBarrier::default().src_access_mask(A::COLOR_ATTACHMENT_WRITE).dst_access_mask(A::COLOR_ATTACHMENT_READ | A::COLOR_ATTACHMENT_WRITE);
                d.cmd_pipeline_barrier(c, S::COLOR_ATTACHMENT_OUTPUT, S::COLOR_ATTACHMENT_OUTPUT, vk::DependencyFlags::empty(), &[after], &[], &[]);
                let area = vk::Rect2D { offset: Default::default(), extent: self.extent };
                d.cmd_begin_render_pass(c, &vk::RenderPassBeginInfo::default().render_pass(self.render_pass).framebuffer(framebuffer).render_area(area), vk::SubpassContents::INLINE);
                d.cmd_bind_pipeline(c, vk::PipelineBindPoint::GRAPHICS, self.pipeline);
                let (w, h) = (self.extent.width as f32, self.extent.height as f32);
                d.cmd_set_viewport(c, 0, &[vk::Viewport { x: 0.0, y: 0.0, width: w, height: h, min_depth: 0.0, max_depth: 1.0 }]);
                let push: Vec<u8> = [w / menu.scale, h / menu.scale, f32::from(u8::from(self.srgb)), 0.0].iter().flat_map(|v| v.to_ne_bytes()).collect();
                d.cmd_push_constants(c, self.layout, STAGES, 0, &push);
                d.cmd_bind_vertex_buffers(c, 0, &[b.buffer], &[0]);
                d.cmd_bind_index_buffer(c, b.buffer, (corners * STRIDE) as u64, vk::IndexType::UINT32);
                let (mut v, mut i) = (0, 0);
                for (clip, m) in meshes {
                    std::ptr::copy_nonoverlapping(m.vertices.as_ptr().cast::<u8>(), b.at.add(v * STRIDE), m.vertices.len() * STRIDE);
                    std::ptr::copy_nonoverlapping(m.indices.as_ptr().cast::<u8>(), b.at.add(corners * STRIDE + i * 4), m.indices.len() * 4);
                    let edge = |p: f32, most: f32| (p * menu.scale).round().clamp(0.0, most);
                    let (x0, y0, x1, y1) = (edge(clip.min.x, w), edge(clip.min.y, h), edge(clip.max.x, w), edge(clip.max.y, h));
                    if let Some(t) = self.textures.get(&m.texture_id).filter(|_| x1 > x0 && y1 > y0) {
                        let clip = vk::Rect2D { offset: vk::Offset2D { x: x0 as i32, y: y0 as i32 }, extent: vk::Extent2D { width: (x1 - x0) as u32, height: (y1 - y0) as u32 } };
                        d.cmd_set_scissor(c, 0, &[clip]);
                        d.cmd_bind_descriptor_sets(c, vk::PipelineBindPoint::GRAPHICS, self.layout, 0, &[t.set], &[]);
                        d.cmd_draw_indexed(c, m.indices.len() as u32, 1, i as u32, v as i32, 0);
                    }
                    v += m.vertices.len();
                    i += m.indices.len();
                }
                d.cmd_end_render_pass(c);
            }
        }
        for id in std::mem::take(&mut menu.textures.free) {
            if let Some(t) = self.textures.remove(&id) {
                self.trash.push((Trash::Tex(t), self.used, 0));
            }
        }
        Ok(())
    }

    /// The card has to be done with it.
    pub unsafe fn destroy(mut self, d: &ash::Device) {
        let mut all: Vec<Trash> = self.trash.drain(..).map(|t| t.0).collect();
        all.extend(self.textures.drain().map(|t| Trash::Tex(t.1)));
        all.extend(self.buffers.drain(..).flatten().map(Trash::Buffer));
        unsafe {
            all.iter().for_each(|t| self.throw(d, t));
            d.destroy_pipeline(self.pipeline, None);
            d.destroy_pipeline_layout(self.layout, None);
            d.destroy_descriptor_pool(self.pool, None);
            d.destroy_descriptor_set_layout(self.set_layout, None);
            d.destroy_sampler(self.sampler, None);
            d.destroy_render_pass(self.render_pass, None);
        }
    }
}
