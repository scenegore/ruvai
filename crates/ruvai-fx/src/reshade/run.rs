//! Running compiled effects on the game's picture.
//!
//! Two pictures take turns: one holds what there is so far, which effects read
//! as COLOR, and a pass to the screen draws to the other.

use super::preset::{Library, Preset};
use super::*;
use crate::effects::back;
use ash::vk::{self, Handle};
use std::time::Instant;

const ALL: vk::ImageSubresourceRange =
    vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: vk::REMAINING_MIP_LEVELS, base_array_layer: 0, layer_count: 1 };

fn at(level: u32) -> vk::ImageSubresourceLayers {
    vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: level, base_array_layer: 0, layer_count: 1 }
}

fn failed(what: &'static str) -> impl Fn(vk::Result) -> String {
    move |e| format!("{what}: {e}")
}

fn twin(f: vk::Format) -> vk::Format {
    match f {
        vk::Format::B8G8R8A8_UNORM => vk::Format::B8G8R8A8_SRGB,
        vk::Format::R8G8B8A8_UNORM => vk::Format::R8G8B8A8_SRGB,
        vk::Format::A8B8G8R8_UNORM_PACK32 => vk::Format::A8B8G8R8_SRGB_PACK32,
        f => f,
    }
}

fn plain(f: vk::Format) -> vk::Format {
    match f {
        vk::Format::B8G8R8A8_SRGB => vk::Format::B8G8R8A8_UNORM,
        vk::Format::R8G8B8A8_SRGB => vk::Format::R8G8B8A8_UNORM,
        vk::Format::A8B8G8R8_SRGB_PACK32 => vk::Format::A8B8G8R8_UNORM_PACK32,
        f => f,
    }
}

fn format(name: &str) -> Result<(vk::Format, u32), String> {
    use vk::Format as F;
    Ok(match name {
        "R8" => (F::R8_UNORM, 1),
        "R16" => (F::R16_UNORM, 2),
        "R16F" => (F::R16_SFLOAT, 2),
        "R32F" => (F::R32_SFLOAT, 4),
        "R32I" => (F::R32_SINT, 4),
        "R32U" => (F::R32_UINT, 4),
        "RG8" | "R8G8" => (F::R8G8_UNORM, 2),
        "RG16" | "R16G16" => (F::R16G16_UNORM, 4),
        "RG16F" | "R16G16F" => (F::R16G16_SFLOAT, 4),
        "RG32F" | "R32G32F" => (F::R32G32_SFLOAT, 8),
        "RGBA8" | "R8G8B8A8" => (F::R8G8B8A8_UNORM, 4),
        "RGBA16" | "R16G16B16A16" => (F::R16G16B16A16_UNORM, 8),
        "RGBA16F" | "R16G16B16A16F" => (F::R16G16B16A16_SFLOAT, 8),
        "RGBA32F" | "R32G32B32A32F" => (F::R32G32B32A32_SFLOAT, 16),
        "RGB10A2" | "R10G10B10A2" => (F::A2B10G10R10_UNORM_PACK32, 4),
        "RG11B10F" | "R11G11B10F" => (F::B10G11R11_UFLOAT_PACK32, 4),
        f => return Err(format!("texture format {f} isn't known")),
    })
}

/// An image with its memory and views.
struct Image {
    image: vk::Image,
    memory: vk::DeviceMemory,
    format: vk::Format,
    size: vk::Extent3D,
    mips: u32,
    /// All sizes, as is and as sRGB.
    views: [vk::ImageView; 2],
    /// Full size only.
    tops: [vk::ImageView; 2],
}

struct Tex {
    desc: Texture,
    img: Image,
    /// Pixels waiting to be sent, in a buffer.
    upload: Option<(vk::Buffer, vk::DeviceMemory)>,
}

struct Draw {
    pipeline: vk::Pipeline,
    render_pass: vk::RenderPass,
    /// To the screen, one for each picture; otherwise only the first.
    framebuffers: [vk::Framebuffer; 2],
    size: vk::Extent2D,
    targets: Vec<usize>,
    stored: Vec<usize>,
    pass: Pass,
}

struct Running {
    file: String,
    uniforms: Vec<Uniform>,
    values: Vec<Vec<f64>>,
    /// For those that move on their own.
    pingpong: Vec<(f64, f64)>,
    slots: u32,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    set_layouts: [vk::DescriptorSetLayout; 4],
    layout: vk::PipelineLayout,
    pool: vk::DescriptorPool,
    /// Uniforms, pictures (reading either of the two), samplers, storages.
    uniform_set: vk::DescriptorSet,
    image_sets: [vk::DescriptorSet; 2],
    sampler_set: vk::DescriptorSet,
    storage_set: vk::DescriptorSet,
    samplers: Vec<vk::Sampler>,
    draws: Vec<Draw>,
}

/// What became of a preset, for whoever shows it.
#[derive(Clone, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub preset: String,
    pub running: Vec<String>,
    pub failed: Vec<(String, String)>,
}

pub struct Chain {
    d: ash::Device,
    memory: vk::PhysicalDeviceMemoryProperties,
    pub extent: vk::Extent2D,
    backs: Vec<Image>,
    depth: Option<Image>,
    depth_pass: vk::RenderPass,
    depth_framebuffer: vk::Framebuffer,
    depth_layout: vk::DescriptorSetLayout,
    depth_pipeline_layout: vk::PipelineLayout,
    depth_pipeline: vk::Pipeline,
    depth_pool: vk::DescriptorPool,
    /// One for each frame that may be on its way.
    depth_sets: Vec<vk::DescriptorSet>,
    pub wants_depth: bool,
    textures: Vec<Tex>,
    running: Vec<Running>,
    fresh: bool,
    pub report: Report,
    started: Instant,
    last: Instant,
    frames: u32,
    random: u32,
}

/// Everything needed to make a chain, away from the game's own thread.
pub struct Order {
    pub d: ash::Device,
    pub memory: vk::PhysicalDeviceMemoryProperties,
    pub extent: vk::Extent2D,
    pub format: vk::Format,
    pub frames: usize,
    pub vendor: u32,
    pub device: u32,
    pub folder: PathBuf,
    pub name: String,
    pub preset: Preset,
    /// Set when nobody waits for it any more.
    pub stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

// Handles and plain tables, used by one thread at a time.
unsafe impl Send for Chain {}

const DEPTH: &str = "
struct P { top: f32, height: f32, reversed: f32, there: f32, area: vec2<f32> }
var<push_constant> p: P;
@group(0) @binding(0) var depth: texture_2d<f32>;
@vertex fn v(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0);
}
@fragment fn f(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    if p.there < 0.5 || at.y < p.top { return vec4<f32>(0.0); }
    let size = vec2<f32>(textureDimensions(depth));
    let y = (at.y - p.top) / (p.height - p.top);
    let t = vec2<f32>(at.x / WIDTH, y) * p.area;
    let d = textureLoad(depth, clamp(vec2<i32>(t), vec2<i32>(0), vec2<i32>(min(p.area, size)) - 1), 0).r;
    return vec4<f32>(select(1.0 - d, d, p.reversed > 0.5), 0.0, 0.0, 1.0);
}";

impl Chain {
    pub fn new(o: Order) -> Result<Self, String> {
        let now = Instant::now();
        let mut c = Self {
            d: o.d.clone(),
            memory: o.memory,
            extent: o.extent,
            backs: vec![],
            depth: None,
            depth_pass: vk::RenderPass::null(),
            depth_framebuffer: vk::Framebuffer::null(),
            depth_layout: vk::DescriptorSetLayout::null(),
            depth_pipeline_layout: vk::PipelineLayout::null(),
            depth_pipeline: vk::Pipeline::null(),
            depth_pool: vk::DescriptorPool::null(),
            depth_sets: vec![],
            wants_depth: false,
            textures: vec![],
            running: vec![],
            fresh: true,
            report: Report { preset: o.name.clone(), ..Default::default() },
            started: now,
            last: now,
            frames: 0,
            random: 0x9e37_79b9,
        };
        // Freed by its drop if any of this fails.
        unsafe { c.build(&o)? };
        Ok(c)
    }

    unsafe fn build(&mut self, o: &Order) -> Result<(), String> {
        let lib = Library::new(&o.folder);
        let back_format = plain(o.format);
        let usage = vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST;
        for _ in 0..2 {
            let i = unsafe { self.image(back_format, o.extent.into(), 1, false, usage)? };
            self.backs.push(i);
        }
        let i = unsafe { self.image(vk::Format::R32_SFLOAT, o.extent.into(), 1, false, usage)? };
        self.depth = Some(i);
        unsafe { self.build_depth(o.frames)? };

        // Techniques of one file that follow each other share its resources;
        // one that comes again later is made again.
        let mut groups: Vec<(PathBuf, Vec<String>)> = vec![];
        for (t, f) in &o.preset.techniques {
            match lib.effect(t, f.as_deref()) {
                None => self.report.failed.push((format!("{t}{}", f.as_ref().map_or(String::new(), |f| format!("@{f}"))), "The shader file isn't there".into())),
                Some(p) => match groups.last_mut() {
                    Some(g) if g.0 == p => g.1.push(t.clone()),
                    _ => groups.push((p, vec![t.clone()])),
                },
            }
        }
        for (path, techs) in groups {
            if o.stop.load(std::sync::atomic::Ordering::Relaxed) {
                return Err("stopped".into());
            }
            let file = path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
            let setting = Setting {
                width: o.extent.width,
                height: o.extent.height,
                reversed: true,
                vendor: o.vendor,
                device: o.device,
                defines: o.preset.defines_for(&file),
                include: lib.include.clone(),
            };
            let made = compile(&path, &setting, Some(&techs)).and_then(|fx| {
                for t in &techs {
                    if !fx.techniques.iter().any(|x| x.name == *t) {
                        return Err(format!("{file} has no technique {t}"));
                    }
                }
                unsafe { self.effect(fx, &file, &techs, &lib, back_format) }
            });
            match made {
                Ok(()) => self.report.running.extend(techs),
                Err(e) => self.report.failed.push((file, e)),
            }
        }
        self.set_values(&o.preset);
        Ok(())
    }

    unsafe fn image(&self, format: vk::Format, size: vk::Extent3D, mips: u32, volume: bool, usage: vk::ImageUsageFlags) -> Result<Image, String> {
        let srgb = twin(format);
        let info = vk::ImageCreateInfo::default()
            .flags(if srgb != format { vk::ImageCreateFlags::MUTABLE_FORMAT | vk::ImageCreateFlags::EXTENDED_USAGE } else { vk::ImageCreateFlags::empty() })
            .image_type(if volume { vk::ImageType::TYPE_3D } else { vk::ImageType::TYPE_2D })
            .format(format)
            .extent(size)
            .mip_levels(mips)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .usage(usage);
        let d = &self.d;
        let mut i = Image { image: vk::Image::null(), memory: vk::DeviceMemory::null(), format, size, mips, views: Default::default(), tops: Default::default() };
        let made = (|| unsafe {
            i.image = d.create_image(&info, None).map_err(failed("image"))?;
            i.memory = back(d, &self.memory, i.image).map_err(failed("memory"))?;
            for (n, f) in [format, srgb].into_iter().enumerate() {
                let view = |levels, usage: vk::ImageUsageFlags| {
                    let mut narrow = vk::ImageViewUsageCreateInfo::default().usage(usage);
                    let info = vk::ImageViewCreateInfo::default()
                        .image(i.image)
                        .view_type(if volume { vk::ImageViewType::TYPE_3D } else { vk::ImageViewType::TYPE_2D })
                        .format(f)
                        .subresource_range(vk::ImageSubresourceRange { level_count: levels, ..ALL })
                        .push_next(&mut narrow);
                    d.create_image_view(&info, None).map_err(failed("view"))
                };
                i.views[n] = view(mips, vk::ImageUsageFlags::SAMPLED)?;
                i.tops[n] = view(1, if n == 1 { usage & !vk::ImageUsageFlags::STORAGE } else { usage })?;
            }
            Ok(())
        })();
        match made {
            Ok(()) => Ok(i),
            Err(e) => {
                unsafe { self.free(&i) };
                Err(e)
            }
        }
    }

    unsafe fn free(&self, i: &Image) {
        unsafe {
            for v in i.views.iter().chain(&i.tops) {
                self.d.destroy_image_view(*v, None);
            }
            self.d.destroy_image(i.image, None);
            self.d.free_memory(i.memory, None);
        }
    }

    unsafe fn render_pass(&self, formats: &[vk::Format], load: vk::AttachmentLoadOp) -> Result<vk::RenderPass, String> {
        let l = vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL;
        let a: Vec<_> = formats
            .iter()
            .map(|f| {
                vk::AttachmentDescription::default()
                    .format(*f)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .load_op(load)
                    .store_op(vk::AttachmentStoreOp::STORE)
                    .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                    .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                    .initial_layout(l)
                    .final_layout(l)
            })
            .collect();
        let r: Vec<_> = (0..a.len() as u32).map(|n| vk::AttachmentReference { attachment: n, layout: l }).collect();
        let s = [vk::SubpassDescription::default().color_attachments(&r)];
        unsafe { self.d.create_render_pass(&vk::RenderPassCreateInfo::default().attachments(&a).subpasses(&s), None) }.map_err(failed("render pass"))
    }

    unsafe fn framebuffer(&self, pass: vk::RenderPass, views: &[vk::ImageView], size: vk::Extent2D) -> Result<vk::Framebuffer, String> {
        let info = vk::FramebufferCreateInfo::default().render_pass(pass).attachments(views).width(size.width).height(size.height).layers(1);
        unsafe { self.d.create_framebuffer(&info, None) }.map_err(failed("framebuffer"))
    }

    unsafe fn build_depth(&mut self, frames: usize) -> Result<(), String> {
        let d = self.d.clone();
        unsafe {
            self.depth_pass = self.render_pass(&[vk::Format::R32_SFLOAT], vk::AttachmentLoadOp::DONT_CARE)?;
            self.depth_framebuffer = self.framebuffer(self.depth_pass, &[self.depth.as_ref().unwrap().tops[0]], self.extent)?;
            let b = [vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT)];
            self.depth_layout = d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&b), None).map_err(failed("set layout"))?;
            let layouts = vec![self.depth_layout; frames];
            let push = [vk::PushConstantRange { stage_flags: vk::ShaderStageFlags::FRAGMENT, offset: 0, size: 24 }];
            self.depth_pipeline_layout =
                d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts[..1]).push_constant_ranges(&push), None).map_err(failed("pipeline layout"))?;
            let sizes = [vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLED_IMAGE, descriptor_count: frames as u32 }];
            self.depth_pool = d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(frames as u32).pool_sizes(&sizes), None).map_err(failed("descriptor pool"))?;
            self.depth_sets = d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(self.depth_pool).set_layouts(&layouts)).map_err(failed("descriptor set"))?;
            let code = crate::effects::spirv(&DEPTH.replace("WIDTH", &format!("{:?}", self.extent.width as f32)))?;
            self.depth_pipeline = self.pipeline(&code, c"v", &code, c"f", self.depth_pipeline_layout, self.depth_pass, 1, None)?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn pipeline(&self, vs: &[u32], vn: &std::ffi::CStr, ps: &[u32], pn: &std::ffi::CStr, layout: vk::PipelineLayout, pass: vk::RenderPass, targets: usize, p: Option<&Pass>) -> Result<vk::Pipeline, String> {
        let d = &self.d;
        unsafe {
            let vm = d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(vs), None).map_err(failed("shader"))?;
            let pm = if ps.is_empty() {
                vk::ShaderModule::null()
            } else {
                match d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(ps), None) {
                    Ok(m) => m,
                    Err(e) => {
                        d.destroy_shader_module(vm, None);
                        return Err(format!("shader: {e}"));
                    }
                }
            };
            let stage = |s, m, n| vk::PipelineShaderStageCreateInfo::default().stage(s).module(m).name(n);
            let stages = [stage(vk::ShaderStageFlags::VERTEX, vm, vn), stage(vk::ShaderStageFlags::FRAGMENT, pm, pn)];
            let vertex = vk::PipelineVertexInputStateCreateInfo::default();
            let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(match p.map(|p| p.topology) {
                Some(Topology::Points) => vk::PrimitiveTopology::POINT_LIST,
                Some(Topology::Lines) => vk::PrimitiveTopology::LINE_LIST,
                Some(Topology::LineStrip) => vk::PrimitiveTopology::LINE_STRIP,
                Some(Topology::TriangleStrip) => vk::PrimitiveTopology::TRIANGLE_STRIP,
                _ => vk::PrimitiveTopology::TRIANGLE_LIST,
            });
            let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
            let raster = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0);
            let samples = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
            let mut one = vk::PipelineColorBlendAttachmentState::default().color_write_mask(vk::ColorComponentFlags::from_raw(p.map_or(15, |p| p.mask)));
            if let Some(b) = p.and_then(|p| p.blend) {
                let (f, o) = (|n: u32| vk::BlendFactor::from_raw(n as i32), |n: u32| vk::BlendOp::from_raw(n as i32));
                one = one
                    .blend_enable(true)
                    .src_color_blend_factor(f(b[0]))
                    .dst_color_blend_factor(f(b[1]))
                    .color_blend_op(o(b[2]))
                    .src_alpha_blend_factor(f(b[3]))
                    .dst_alpha_blend_factor(f(b[4]))
                    .alpha_blend_op(o(b[5]));
            }
            let write = vec![one; targets];
            let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&write);
            let dynamic = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
            let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic);
            let info = vk::GraphicsPipelineCreateInfo::default()
                .stages(&stages[..if ps.is_empty() { 1 } else { 2 }])
                .vertex_input_state(&vertex)
                .input_assembly_state(&assembly)
                .viewport_state(&viewport)
                .rasterization_state(&raster)
                .multisample_state(&samples)
                .color_blend_state(&blend)
                .dynamic_state(&dynamic)
                .layout(layout)
                .render_pass(pass);
            let made = d.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None);
            d.destroy_shader_module(vm, None);
            d.destroy_shader_module(pm, None);
            made.map(|p| p[0]).map_err(|(_, e)| format!("pipeline: {e}"))
        }
    }

    unsafe fn effect(&mut self, fx: Effect, file: &str, techs: &[String], lib: &Library, back_format: vk::Format) -> Result<(), String> {
        let d = self.d.clone();
        // Textures of the same name and kind are one, across effects too.
        let mut place = vec![usize::MAX; fx.textures.len()];
        for (n, t) in fx.textures.iter().enumerate() {
            let used = fx.images.iter().any(|i| i.0 == n) || fx.storages.contains(&n) || t.drawn;
            if t.role != Role::Own || !used {
                continue;
            }
            let same = |x: &&Tex| x.desc.name == t.name && x.desc.size == t.size && x.desc.format == t.format && x.desc.mips == t.mips && x.desc.source == t.source && (x.desc.stored || !t.stored);
            place[n] = match self.textures.iter().position(|x| same(&x)) {
                Some(p) => p,
                None => {
                    let made = unsafe { self.texture(t, lib)? };
                    self.textures.push(made);
                    self.textures.len() - 1
                }
            };
        }
        let at = self.running.len();
        self.running.push(Running {
            file: file.into(),
            values: fx.uniforms.iter().map(|u| u.start.clone()).collect(),
            pingpong: vec![(f64::NAN, 1.0); fx.uniforms.len()],
            uniforms: fx.uniforms.clone(),
            slots: fx.slots,
            buffer: vk::Buffer::null(),
            memory: vk::DeviceMemory::null(),
            set_layouts: Default::default(),
            layout: vk::PipelineLayout::null(),
            pool: vk::DescriptorPool::null(),
            uniform_set: vk::DescriptorSet::null(),
            image_sets: Default::default(),
            sampler_set: vk::DescriptorSet::null(),
            storage_set: vk::DescriptorSet::null(),
            samplers: vec![],
            draws: vec![],
        });
        let made = unsafe { self.fill(&d, at, &fx, techs, &place, back_format) };
        if made.is_err() {
            let r = self.running.pop().unwrap();
            unsafe { self.free_running(&r) };
        } else {
            self.wants_depth |= fx.images.iter().any(|i| fx.textures[i.0].role == Role::Depth);
        }
        made
    }

    unsafe fn texture(&self, t: &Texture, lib: &Library) -> Result<Tex, String> {
        let (f, bytes) = format(&t.format)?;
        let size = vk::Extent3D { width: t.size[0], height: t.size[1], depth: t.size[2] };
        let most = size.width.max(size.height).max(size.depth).ilog2() + 1;
        let mut usage = vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST;
        if t.drawn {
            usage |= vk::ImageUsageFlags::COLOR_ATTACHMENT;
        }
        if t.stored {
            usage |= vk::ImageUsageFlags::STORAGE;
        }
        let img = unsafe { self.image(f, size, t.mips.min(most), t.volume, usage) }.map_err(|e| format!("{}: {e}", t.name))?;
        let mut tex = Tex { desc: t.clone(), img, upload: None };
        if let Some(s) = &t.source {
            let made = picture(lib, s, t, bytes).and_then(|px| unsafe { self.staging(&px) });
            match made {
                Ok(u) => tex.upload = Some(u),
                Err(e) => {
                    unsafe { self.free(&tex.img) };
                    return Err(e);
                }
            }
        }
        Ok(tex)
    }

    unsafe fn staging(&self, px: &[u8]) -> Result<(vk::Buffer, vk::DeviceMemory), String> {
        let d = &self.d;
        unsafe {
            let (b, m) = self.buffer(px.len() as u64, vk::BufferUsageFlags::TRANSFER_SRC, vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT)?;
            match d.map_memory(m, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()) {
                Ok(p) => std::ptr::copy_nonoverlapping(px.as_ptr(), p.cast(), px.len()),
                Err(e) => {
                    d.destroy_buffer(b, None);
                    d.free_memory(m, None);
                    return Err(format!("memory: {e}"));
                }
            }
            d.unmap_memory(m);
            Ok((b, m))
        }
    }

    unsafe fn buffer(&self, size: u64, usage: vk::BufferUsageFlags, want: vk::MemoryPropertyFlags) -> Result<(vk::Buffer, vk::DeviceMemory), String> {
        let d = &self.d;
        unsafe {
            let b = d.create_buffer(&vk::BufferCreateInfo::default().size(size).usage(usage), None).map_err(failed("buffer"))?;
            let needs = d.get_buffer_memory_requirements(b);
            let kinds = &self.memory.memory_types[..self.memory.memory_type_count as usize];
            let kind = kinds.iter().enumerate().position(|(i, k)| needs.memory_type_bits >> i & 1 == 1 && k.property_flags.contains(want));
            let m = kind
                .ok_or("no memory of the kind needed".to_string())
                .and_then(|k| d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(needs.size).memory_type_index(k as u32), None).map_err(failed("memory")));
            let m = m.inspect_err(|_| d.destroy_buffer(b, None))?;
            if let Err(e) = d.bind_buffer_memory(b, m, 0) {
                d.destroy_buffer(b, None);
                d.free_memory(m, None);
                return Err(format!("memory: {e}"));
            }
            Ok((b, m))
        }
    }

    unsafe fn fill(&mut self, d: &ash::Device, n: usize, fx: &Effect, techs: &[String], place: &[usize], back_format: vk::Format) -> Result<(), String> {
        use vk::DescriptorType as D;
        unsafe {
            let bytes = fx.slots as u64 * 16;
            if bytes > 65536 {
                return Err("too many settings".into());
            }
            let (b, m) = self.buffer(bytes, vk::BufferUsageFlags::UNIFORM_BUFFER | vk::BufferUsageFlags::TRANSFER_DST, vk::MemoryPropertyFlags::DEVICE_LOCAL)?;
            (self.running[n].buffer, self.running[n].memory) = (b, m);
            let stages = vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT | vk::ShaderStageFlags::COMPUTE;
            let kinds = [(D::UNIFORM_BUFFER, 1), (D::SAMPLED_IMAGE, fx.images.len()), (D::SAMPLER, fx.samplers.len()), (D::STORAGE_IMAGE, fx.storages.len())];
            for (i, (ty, count)) in kinds.iter().enumerate() {
                let b: Vec<_> = (0..*count as u32).map(|k| vk::DescriptorSetLayoutBinding::default().binding(k).descriptor_type(*ty).descriptor_count(1).stage_flags(stages)).collect();
                self.running[n].set_layouts[i] = d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&b), None).map_err(failed("set layout"))?;
            }
            let l = self.running[n].set_layouts;
            self.running[n].layout = d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&l), None).map_err(failed("pipeline layout"))?;
            let sizes = kinds.map(|(ty, c)| vk::DescriptorPoolSize { ty, descriptor_count: (c as u32 * if ty == D::SAMPLED_IMAGE { 2 } else { 1 }).max(1) });
            let pool = d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(5).pool_sizes(&sizes), None).map_err(failed("descriptor pool"))?;
            self.running[n].pool = pool;
            let all = [l[0], l[1], l[1], l[2], l[3]];
            let sets = d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&all)).map_err(failed("descriptor set"))?;
            for s in &fx.samplers {
                let made = d.create_sampler(&sampler(s), None).map_err(failed("sampler"))?;
                self.running[n].samplers.push(made);
            }
            let r = &mut self.running[n];
            (r.uniform_set, r.image_sets, r.sampler_set, r.storage_set) = (sets[0], [sets[1], sets[2]], sets[3], sets[4]);

            let info = [vk::DescriptorBufferInfo { buffer: b, offset: 0, range: vk::WHOLE_SIZE }];
            d.update_descriptor_sets(&[vk::WriteDescriptorSet::default().dst_set(sets[0]).descriptor_type(D::UNIFORM_BUFFER).buffer_info(&info)], &[]);
            let set = |set, k: usize, ty, info: vk::DescriptorImageInfo| {
                let info = [info];
                d.update_descriptor_sets(&[vk::WriteDescriptorSet::default().dst_set(set).dst_binding(k as u32).descriptor_type(ty).image_info(&info)], &[]);
            };
            let ready = vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;
            for (k, (t, srgb)) in fx.images.iter().enumerate() {
                for side in 0..2 {
                    let img = match fx.textures[*t].role {
                        Role::Colour => &self.backs[side],
                        Role::Depth => self.depth.as_ref().unwrap(),
                        Role::Own => &self.textures[place[*t]].img,
                    };
                    set(sets[1 + side], k, D::SAMPLED_IMAGE, vk::DescriptorImageInfo::default().image_view(img.views[*srgb as usize]).image_layout(ready));
                }
            }
            for (k, s) in self.running[n].samplers.iter().enumerate() {
                set(sets[3], k, D::SAMPLER, vk::DescriptorImageInfo::default().sampler(*s));
            }
            for (k, t) in fx.storages.iter().enumerate() {
                if place[*t] == usize::MAX {
                    return Err("a compute shader can't write to the screen".into());
                }
                set(sets[4], k, D::STORAGE_IMAGE, vk::DescriptorImageInfo::default().image_view(self.textures[place[*t]].img.tops[0]).image_layout(vk::ImageLayout::GENERAL));
            }

            for name in techs {
                let tech = fx.techniques.iter().find(|t| t.name == *name).unwrap();
                for p in &tech.passes {
                    let made = self.draw_for(d, n, fx, p, place, back_format).map_err(|e| format!("{name}: {e}"))?;
                    self.running[n].draws.push(made);
                }
            }
        }
        Ok(())
    }

    unsafe fn draw_for(&self, d: &ash::Device, n: usize, fx: &Effect, p: &Pass, place: &[usize], back_format: vk::Format) -> Result<Draw, String> {
        let layout = self.running[n].layout;
        let mut out = Draw {
            pipeline: vk::Pipeline::null(),
            render_pass: vk::RenderPass::null(),
            framebuffers: Default::default(),
            size: self.extent,
            targets: vec![],
            stored: vec![],
            pass: Pass { vertex: vec![], pixel: vec![], compute: vec![], ..p.clone() },
        };
        unsafe {
            if !p.compute.is_empty() {
                out.stored = fx.storages.iter().map(|t| place[*t]).collect();
                let m = d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&p.compute), None).map_err(failed("shader"))?;
                let stage = vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(m).name(c"main");
                let made = d.create_compute_pipelines(vk::PipelineCache::null(), &[vk::ComputePipelineCreateInfo::default().stage(stage).layout(layout)], None);
                d.destroy_shader_module(m, None);
                out.pipeline = made.map(|p| p[0]).map_err(|(_, e)| format!("pipeline: {e}"))?;
                return Ok(out);
            }
            let srgb = p.srgb as usize;
            let mut formats = vec![];
            let mut views = vec![];
            for t in &p.targets {
                let t = place.get(*t).copied().filter(|t| *t != usize::MAX).ok_or("a pass draws to a texture that can't be drawn to")?;
                let img = &self.textures[t].img;
                out.targets.push(t);
                out.size = vk::Extent2D { width: img.size.width, height: img.size.height };
                formats.push(if p.srgb { twin(img.format) } else { img.format });
                views.push(img.tops[srgb]);
            }
            let screen = p.targets.is_empty();
            if screen {
                formats.push(if p.srgb { twin(back_format) } else { back_format });
            }
            let load = if p.clear {
                vk::AttachmentLoadOp::CLEAR
            } else if screen && !p.partial {
                vk::AttachmentLoadOp::DONT_CARE
            } else {
                vk::AttachmentLoadOp::LOAD
            };
            let made = (|| {
                out.render_pass = self.render_pass(&formats, load)?;
                if screen {
                    for (k, b) in self.backs.iter().enumerate() {
                        out.framebuffers[k] = self.framebuffer(out.render_pass, &[b.tops[srgb]], out.size)?;
                    }
                } else {
                    out.framebuffers[0] = self.framebuffer(out.render_pass, &views, out.size)?;
                }
                out.pipeline = self.pipeline(&p.vertex, c"main", &p.pixel, c"main", layout, out.render_pass, formats.len(), Some(p))?;
                Ok(())
            })();
            match made {
                Ok(()) => Ok(out),
                Err(e) => {
                    self.free_draw(&out);
                    Err(e)
                }
            }
        }
    }

    /// Take the settings from a preset; what it leaves out goes back to the
    /// effect's own.
    pub fn set_values(&mut self, p: &Preset) {
        for r in &mut self.running {
            for (u, v) in r.uniforms.iter().zip(&mut r.values) {
                let own = &u.start;
                *v = match p.numbers(&r.file, &u.name) {
                    Some(n) if !n.is_empty() && !u.notes.contains_key("source") => (0..own.len()).map(|i| n.get(i).copied().unwrap_or(own[i])).collect(),
                    _ => own.clone(),
                };
            }
        }
    }

    /// Record everything. The picture comes in `input` and goes out in
    /// `output`, both of the window's size and format, both in the layouts
    /// for transfers.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn record(&mut self, c: vk::CommandBuffer, frame: usize, input: vk::Image, output: vk::Image, scene: Option<&crate::effects::Scene>, top: f32) {
        use vk::{AccessFlags as A, ImageLayout as L, PipelineStageFlags as S};
        type Use = (S, A, L);
        let d = self.d.clone();
        let turn = |image, from: Use, to: Use| {
            let b = vk::ImageMemoryBarrier::default()
                .image(image)
                .src_access_mask(from.1)
                .old_layout(from.2)
                .dst_access_mask(to.1)
                .new_layout(to.2)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .subresource_range(ALL);
            unsafe { d.cmd_pipeline_barrier(c, from.0, to.0, vk::DependencyFlags::empty(), &[], &[], &[b]) };
        };
        let shaders = S::VERTEX_SHADER | S::FRAGMENT_SHADER | S::COMPUTE_SHADER;
        let read: Use = (shaders, A::SHADER_READ, L::SHADER_READ_ONLY_OPTIMAL);
        let write: Use = (S::COLOR_ATTACHMENT_OUTPUT, A::COLOR_ATTACHMENT_WRITE | A::COLOR_ATTACHMENT_READ, L::COLOR_ATTACHMENT_OPTIMAL);
        let from: Use = (S::TRANSFER, A::TRANSFER_READ, L::TRANSFER_SRC_OPTIMAL);
        let to: Use = (S::TRANSFER, A::TRANSFER_WRITE, L::TRANSFER_DST_OPTIMAL);
        let store: Use = (S::COMPUTE_SHADER, A::SHADER_WRITE | A::SHADER_READ, L::GENERAL);
        let unused: Use = (S::ALL_COMMANDS, A::MEMORY_WRITE, L::UNDEFINED);
        // What a frame leaves behind is read by the next, so nothing here is
        // thrown away but the pictures filled anew.
        let whole = vk::ImageCopy::default().src_subresource(at(0)).dst_subresource(at(0)).extent(self.extent.into());
        unsafe {
            if std::mem::take(&mut self.fresh) {
                for t in &mut self.textures {
                    turn(t.img.image, unused, to);
                    d.cmd_clear_color_image(c, t.img.image, L::TRANSFER_DST_OPTIMAL, &vk::ClearColorValue::default(), &[ALL]);
                    turn(t.img.image, to, to);
                    if let Some((b, _)) = t.upload {
                        let part = vk::BufferImageCopy::default().image_subresource(at(0)).image_extent(t.img.size);
                        d.cmd_copy_buffer_to_image(c, b, t.img.image, L::TRANSFER_DST_OPTIMAL, &[part]);
                    }
                    turn(t.img.image, to, read);
                    if t.upload.is_some() && t.img.mips > 1 {
                        shrink(&d, c, &t.img);
                    }
                }
                turn(self.backs[1].image, unused, read);
            }
            turn(self.backs[0].image, unused, to);
            d.cmd_copy_image(c, input, L::TRANSFER_SRC_OPTIMAL, self.backs[0].image, L::TRANSFER_DST_OPTIMAL, &[whole]);
            turn(self.backs[0].image, to, read);

            let view = |size: vk::Extent2D| {
                let area = vk::Rect2D { offset: vk::Offset2D::default(), extent: size };
                d.cmd_set_viewport(c, 0, &[vk::Viewport { x: 0.0, y: 0.0, width: size.width as f32, height: size.height as f32, min_depth: 0.0, max_depth: 1.0 }]);
                d.cmd_set_scissor(c, 0, &[area]);
                area
            };
            {
                let depth = self.depth.as_ref().unwrap();
                turn(depth.image, unused, write);
                let set = self.depth_sets[frame % self.depth_sets.len()];
                let info = [vk::DescriptorImageInfo::default().image_view(scene.map_or(self.backs[0].views[0], |s| s.view)).image_layout(L::SHADER_READ_ONLY_OPTIMAL)];
                d.update_descriptor_sets(&[vk::WriteDescriptorSet::default().dst_set(set).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&info)], &[]);
                let area = view(self.extent);
                d.cmd_begin_render_pass(c, &vk::RenderPassBeginInfo::default().render_pass(self.depth_pass).framebuffer(self.depth_framebuffer).render_area(area), vk::SubpassContents::INLINE);
                d.cmd_bind_pipeline(c, vk::PipelineBindPoint::GRAPHICS, self.depth_pipeline);
                d.cmd_bind_descriptor_sets(c, vk::PipelineBindPoint::GRAPHICS, self.depth_pipeline_layout, 0, &[set], &[]);
                let p = [
                    top,
                    self.extent.height as f32,
                    scene.map_or(0.0, |s| f32::from(u8::from(s.reversed))),
                    f32::from(u8::from(scene.is_some())),
                    scene.map_or(1.0, |s| s.area.width as f32),
                    scene.map_or(1.0, |s| s.area.height as f32),
                ];
                let bytes: Vec<u8> = p.iter().flat_map(|v| v.to_ne_bytes()).collect();
                d.cmd_push_constants(c, self.depth_pipeline_layout, vk::ShaderStageFlags::FRAGMENT, 0, &bytes);
                d.cmd_draw(c, 3, 1, 0, 0);
                d.cmd_end_render_pass(c);
                turn(depth.image, write, read);
            }

            self.frames = self.frames.wrapping_add(1);
            let now = Instant::now();
            let times = Times { took: (now - self.last).as_secs_f64() * 1000.0, since: (now - self.started).as_secs_f64() * 1000.0, frame: self.frames, depth: scene.is_some() };
            self.last = now;
            let before = vk::MemoryBarrier::default().src_access_mask(A::UNIFORM_READ).dst_access_mask(A::TRANSFER_WRITE);
            d.cmd_pipeline_barrier(c, S::ALL_COMMANDS, S::TRANSFER, vk::DependencyFlags::empty(), &[before], &[], &[]);
            for r in &mut self.running {
                let bytes = r.uniforms(&times, &mut self.random);
                d.cmd_update_buffer(c, r.buffer, 0, &bytes);
            }
            let after = vk::MemoryBarrier::default().src_access_mask(A::TRANSFER_WRITE).dst_access_mask(A::UNIFORM_READ);
            d.cmd_pipeline_barrier(c, S::TRANSFER, shaders, vk::DependencyFlags::empty(), &[after], &[], &[]);

            let mut now = 0;
            for r in &self.running {
                for p in &r.draws {
                    let sets = [r.uniform_set, r.image_sets[now], r.sampler_set, r.storage_set];
                    if p.render_pass.is_null() {
                        for t in &p.stored {
                            turn(self.textures[*t].img.image, read, store);
                        }
                        d.cmd_bind_pipeline(c, vk::PipelineBindPoint::COMPUTE, p.pipeline);
                        d.cmd_bind_descriptor_sets(c, vk::PipelineBindPoint::COMPUTE, r.layout, 0, &sets, &[]);
                        d.cmd_dispatch(c, p.pass.groups[0], p.pass.groups[1], p.pass.groups[2]);
                        for t in &p.stored {
                            turn(self.textures[*t].img.image, store, read);
                        }
                        continue;
                    }
                    let screen = p.targets.is_empty();
                    let mut framebuffer = p.framebuffers[0];
                    if screen {
                        let (old, new) = (self.backs[now].image, self.backs[1 - now].image);
                        framebuffer = p.framebuffers[1 - now];
                        if p.pass.partial && !p.pass.clear {
                            turn(old, read, from);
                            turn(new, read, to);
                            d.cmd_copy_image(c, old, L::TRANSFER_SRC_OPTIMAL, new, L::TRANSFER_DST_OPTIMAL, &[whole]);
                            turn(old, from, read);
                            turn(new, to, write);
                        } else {
                            turn(new, read, write);
                        }
                    }
                    for t in &p.targets {
                        turn(self.textures[*t].img.image, read, write);
                    }
                    let area = view(p.size);
                    let clear = vec![vk::ClearValue::default(); p.targets.len().max(1)];
                    d.cmd_begin_render_pass(
                        c,
                        &vk::RenderPassBeginInfo::default().render_pass(p.render_pass).framebuffer(framebuffer).render_area(area).clear_values(&clear),
                        vk::SubpassContents::INLINE,
                    );
                    d.cmd_bind_pipeline(c, vk::PipelineBindPoint::GRAPHICS, p.pipeline);
                    d.cmd_bind_descriptor_sets(c, vk::PipelineBindPoint::GRAPHICS, r.layout, 0, &sets, &[]);
                    d.cmd_draw(c, p.pass.vertices, 1, 0, 0);
                    d.cmd_end_render_pass(c);
                    for t in &p.targets {
                        let img = &self.textures[*t].img;
                        turn(img.image, write, read);
                        if img.mips > 1 && p.pass.mipmaps {
                            shrink(&d, c, img);
                        }
                    }
                    if screen {
                        now = 1 - now;
                        turn(self.backs[now].image, write, read);
                    }
                }
            }
            turn(self.backs[now].image, read, from);
            d.cmd_copy_image(c, self.backs[now].image, L::TRANSFER_SRC_OPTIMAL, output, L::TRANSFER_DST_OPTIMAL, &[whole]);
            turn(self.backs[now].image, from, read);
        }
    }

    unsafe fn free_draw(&self, p: &Draw) {
        unsafe {
            self.d.destroy_pipeline(p.pipeline, None);
            p.framebuffers.iter().for_each(|f| self.d.destroy_framebuffer(*f, None));
            self.d.destroy_render_pass(p.render_pass, None);
        }
    }

    unsafe fn free_running(&self, r: &Running) {
        let d = &self.d;
        unsafe {
            r.draws.iter().for_each(|p| self.free_draw(p));
            r.samplers.iter().for_each(|s| d.destroy_sampler(*s, None));
            d.destroy_descriptor_pool(r.pool, None);
            d.destroy_pipeline_layout(r.layout, None);
            r.set_layouts.iter().for_each(|l| d.destroy_descriptor_set_layout(*l, None));
            d.destroy_buffer(r.buffer, None);
            d.free_memory(r.memory, None);
        }
    }
}

/// The card has to be done with it.
impl Drop for Chain {
    fn drop(&mut self) {
        let d = &self.d;
        unsafe {
            self.running.iter().for_each(|r| self.free_running(r));
            for t in &self.textures {
                self.free(&t.img);
                if let Some((b, m)) = t.upload {
                    d.destroy_buffer(b, None);
                    d.free_memory(m, None);
                }
            }
            d.destroy_pipeline(self.depth_pipeline, None);
            d.destroy_pipeline_layout(self.depth_pipeline_layout, None);
            d.destroy_descriptor_pool(self.depth_pool, None);
            d.destroy_descriptor_set_layout(self.depth_layout, None);
            d.destroy_framebuffer(self.depth_framebuffer, None);
            d.destroy_render_pass(self.depth_pass, None);
            self.backs.iter().chain(&self.depth).for_each(|i| self.free(i));
        }
    }
}

struct Times {
    took: f64,
    since: f64,
    frame: u32,
    depth: bool,
}

impl Running {
    /// The buffer as the shaders read it: a vec4 for each value or row.
    fn uniforms(&mut self, t: &Times, random: &mut u32) -> Vec<u8> {
        let mut out = vec![0u8; self.slots as usize * 16];
        for (i, u) in self.uniforms.iter().enumerate() {
            let Some(slot) = u.slot else { continue };
            let number = |k: &str, n: usize, or: f64| match u.notes.get(k) {
                Some(Note::Number(v)) => v.get(n).copied().unwrap_or(or),
                _ => or,
            };
            let special = match u.notes.get("source") {
                Some(Note::Text(s)) => Some(match &**s {
                    "frametime" => vec![t.took],
                    "framecount" => vec![t.frame as f64],
                    "timer" => vec![t.since],
                    "bufready_depth" => vec![f64::from(u8::from(t.depth))],
                    "date" => date(),
                    "random" => {
                        *random ^= *random << 13;
                        *random ^= *random >> 17;
                        *random ^= *random << 5;
                        let (lo, hi) = (number("min", 0, 0.0), number("max", 0, 32767.0));
                        vec![lo + (*random as f64 % (hi - lo + 1.0).max(1.0))]
                    }
                    "pingpong" => {
                        let (lo, hi) = (number("min", 0, 0.0), number("max", 0, 1.0));
                        let (v, way) = &mut self.pingpong[i];
                        if v.is_nan() {
                            *v = lo;
                        }
                        let (slow, fast) = (number("step", 0, 1.0), number("step", 1, 0.0));
                        let speed = if fast > slow { slow + (*random as f64 / u32::MAX as f64) * (fast - slow) } else { slow };
                        let smooth = number("smoothing", 0, 0.0);
                        let near = if smooth > 0.0 { ((*v - lo).min(hi - *v) / (hi - lo) * 2.0).clamp(0.05, 1.0).powf(smooth) } else { 1.0 };
                        *v = (*v + *way * speed * near * t.took / 1000.0).clamp(lo, hi);
                        if *v >= hi {
                            *way = -1.0;
                        } else if *v <= lo {
                            *way = 1.0;
                        }
                        vec![*v, *way]
                    }
                    _ => vec![],
                }),
                _ => None,
            };
            let v = special.as_ref().unwrap_or(&self.values[i]);
            let across = if u.cols > 1 && u.rows > 1 { u.cols } else { u.rows * u.cols } as usize;
            for (n, x) in v.iter().enumerate().take(u.rows as usize * u.cols as usize) {
                let at = (slot as usize + n / across) * 16 + n % across * 4;
                let raw = match u.base {
                    Base::Bool => u32::from(*x != 0.0),
                    Base::Int => *x as i64 as i32 as u32,
                    Base::Uint => *x as i64 as u32,
                    _ => (*x as f32).to_bits(),
                };
                if let Some(o) = out.get_mut(at..at + 4) {
                    o.copy_from_slice(&raw.to_ne_bytes());
                }
            }
        }
        out
    }
}

/// Year, month, day, seconds since midnight.
fn date() -> Vec<f64> {
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let z = s / 86400 + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    vec![(yoe + era * 400 + i64::from(month <= 2)) as f64, month as f64, (doy - (153 * mp + 2) / 5 + 1) as f64, (s % 86400) as f64]
}

fn sampler(s: &SamplerDef) -> vk::SamplerCreateInfo<'static> {
    let mode = |a: Address| match a {
        Address::Clamp => vk::SamplerAddressMode::CLAMP_TO_EDGE,
        Address::Repeat => vk::SamplerAddressMode::REPEAT,
        Address::Mirror => vk::SamplerAddressMode::MIRRORED_REPEAT,
        Address::Border => vk::SamplerAddressMode::CLAMP_TO_BORDER,
    };
    let filter = |l: bool| if l { vk::Filter::LINEAR } else { vk::Filter::NEAREST };
    vk::SamplerCreateInfo::default()
        .address_mode_u(mode(s.address[0]))
        .address_mode_v(mode(s.address[1]))
        .address_mode_w(mode(s.address[2]))
        .min_filter(filter(s.linear[0]))
        .mag_filter(filter(s.linear[1]))
        .mipmap_mode(if s.linear[2] { vk::SamplerMipmapMode::LINEAR } else { vk::SamplerMipmapMode::NEAREST })
        .min_lod(s.lod[0].max(-1000.0))
        .max_lod(s.lod[1].max(s.lod[0]))
        .mip_lod_bias(s.lod[2].clamp(-4.0, 4.0))
        .border_color(vk::BorderColor::FLOAT_TRANSPARENT_BLACK)
}

/// Fill in the smaller sizes from the full one.
unsafe fn shrink(d: &ash::Device, c: vk::CommandBuffer, i: &Image) {
    use vk::{AccessFlags as A, ImageLayout as L, PipelineStageFlags as S};
    let shaders = S::VERTEX_SHADER | S::FRAGMENT_SHADER | S::COMPUTE_SHADER;
    let turn = |level: u32, from: (S, A, L), to: (S, A, L)| {
        let b = vk::ImageMemoryBarrier::default()
            .image(i.image)
            .src_access_mask(from.1)
            .old_layout(from.2)
            .dst_access_mask(to.1)
            .new_layout(to.2)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .subresource_range(vk::ImageSubresourceRange { base_mip_level: level, level_count: 1, ..ALL });
        unsafe { d.cmd_pipeline_barrier(c, from.0, to.0, vk::DependencyFlags::empty(), &[], &[], &[b]) };
    };
    let read = (shaders, A::SHADER_READ, L::SHADER_READ_ONLY_OPTIMAL);
    let from = (S::TRANSFER, A::TRANSFER_READ, L::TRANSFER_SRC_OPTIMAL);
    let to = (S::TRANSFER, A::TRANSFER_WRITE, L::TRANSFER_DST_OPTIMAL);
    let size = |l: u32| vk::Offset3D { x: (i.size.width >> l).max(1) as i32, y: (i.size.height >> l).max(1) as i32, z: (i.size.depth >> l).max(1) as i32 };
    // Whole numbers can't be averaged.
    let filter = if matches!(i.format, vk::Format::R32_SINT | vk::Format::R32_UINT) { vk::Filter::NEAREST } else { vk::Filter::LINEAR };
    turn(0, read, from);
    for level in 1..i.mips {
        turn(level, (shaders, A::empty(), L::UNDEFINED), to);
        let blit = vk::ImageBlit::default().src_subresource(at(level - 1)).src_offsets([vk::Offset3D::default(), size(level - 1)]).dst_subresource(at(level)).dst_offsets([vk::Offset3D::default(), size(level)]);
        unsafe { d.cmd_blit_image(c, i.image, L::TRANSFER_SRC_OPTIMAL, i.image, L::TRANSFER_DST_OPTIMAL, &[blit], filter) };
        turn(level, to, from);
    }
    for level in 0..i.mips {
        turn(level, from, read);
    }
}

/// A picture file as the texture wants it.
fn picture(lib: &Library, name: &str, t: &Texture, bytes: u32) -> Result<Vec<u8>, String> {
    let path = lib.picture(name).ok_or_else(|| format!("the picture {name} isn't there"))?;
    let img = image::open(&path).map_err(|e| format!("{name}: {e}"))?;
    if t.volume {
        return Err(format!("{name}: 3D pictures aren't supported yet"));
    }
    let (w, h) = (t.size[0], t.size[1]);
    let img = if (img.width(), img.height()) == (w, h) { img } else { img.resize_exact(w, h, image::imageops::FilterType::Triangle) };
    let px = img.to_rgba8().into_raw();
    Ok(match (&*t.format, bytes) {
        ("RGBA8" | "R8G8B8A8", _) => px,
        ("RG8" | "R8G8", _) => px.chunks_exact(4).flat_map(|p| [p[0], p[1]]).collect(),
        ("R8", _) => px.chunks_exact(4).map(|p| p[0]).collect(),
        (f @ ("R32F" | "RG32F" | "RGBA32F"), n) => {
            let _ = f;
            px.chunks_exact(4).flat_map(|p| p[..n as usize / 4].iter().flat_map(|v| (*v as f32 / 255.0).to_ne_bytes()).collect::<Vec<_>>()).collect()
        }
        (f, _) => return Err(format!("{name}: a picture can't fill a {f} texture")),
    })
}
