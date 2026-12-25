//! Drawing the effects: each is one pass over the whole picture, reading the
//! result of the pass before it.

use crate::config::Config;
use ash::vk::{self, Handle};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    Fxaa,
    Ao,
    AoApply,
    Reflect,
    Dof,
    Bloom,
    Sharpen,
    Colour,
    ShowDepth,
    /// The first and last, when menus are kept clean.
    World,
    MenusBack,
    /// The ReShade preset, and a plain copy for when it comes last.
    Reshade,
    Plain,
}

impl Pass {
    /// Reads smaller copies of the picture too.
    fn wants_mips(self) -> bool {
        matches!(self, Self::Reflect | Self::Dof | Self::Bloom)
    }

    fn wants_world(self) -> bool {
        matches!(self, Self::World | Self::MenusBack)
    }

    fn wants_depth(self) -> bool {
        matches!(self, Self::Ao | Self::AoApply | Self::Reflect | Self::Dof | Self::ShowDepth)
    }
}

const COMMON: &str = include_str!("shaders/common.wgsl");
const DEPTH: &str = include_str!("shaders/depth.wgsl");
const MENUS: &str = include_str!("shaders/menus.wgsl");
const PASSES: [(Pass, &str); 12] = [
    (Pass::Plain, include_str!("shaders/plain.wgsl")),
    (Pass::World, include_str!("shaders/world.wgsl")),
    (Pass::MenusBack, include_str!("shaders/menus_back.wgsl")),
    (Pass::Fxaa, include_str!("shaders/fxaa.wgsl")),
    (Pass::Ao, include_str!("shaders/ao.wgsl")),
    (Pass::AoApply, include_str!("shaders/ao_apply.wgsl")),
    (Pass::Reflect, include_str!("shaders/reflect.wgsl")),
    (Pass::Dof, include_str!("shaders/dof.wgsl")),
    (Pass::Bloom, include_str!("shaders/bloom.wgsl")),
    (Pass::ShowDepth, include_str!("shaders/show_depth.wgsl")),
    (Pass::Sharpen, include_str!("shaders/sharpen.wgsl")),
    (Pass::Colour, include_str!("shaders/colour.wgsl")),
];

fn source(pass: Pass, text: &str) -> String {
    let more = match pass {
        _ if pass.wants_depth() => DEPTH,
        _ if pass.wants_world() => MENUS,
        _ => "",
    };
    format!("{COMMON}\n{more}\n{text}")
}

/// The passes these settings need, in order: smooth first, so sharpening
/// doesn't bring the jagged edges back out, and grain last. `depth`: the
/// game's depth is there to use, in a format that has room for ambient
/// shadows in its alpha. `world`: so is the picture without its menus.
pub fn passes(c: &Config, depth: bool, world: bool, preset: bool) -> Vec<Pass> {
    let mut v = Vec::new();
    if c.enabled {
        if c.show_depth && depth {
            return vec![Pass::ShowDepth];
        }
        if c.fxaa {
            v.push(Pass::Fxaa);
        }
        if c.ao > 0.0 && depth {
            v.extend([Pass::Ao, Pass::AoApply]);
        }
        if c.reflect > 0.0 && depth {
            v.push(Pass::Reflect);
        }
        if c.dof > 0.0 && depth {
            v.push(Pass::Dof);
        }
        if c.bloom > 0.0 {
            v.push(Pass::Bloom);
        }
        if c.sharpen > 0.0 {
            v.push(Pass::Sharpen);
        }
        if c.colours() {
            v.push(Pass::Colour);
        }
    }
    if preset && c.enabled && !c.show_depth {
        v.push(Pass::Reshade);
        if !(world && c.clean_menus) {
            v.push(Pass::Plain);
        }
    }
    if world && c.clean_menus && !v.is_empty() {
        v.insert(0, Pass::World);
        v.push(Pass::MenusBack);
    }
    v
}

/// The pictures of a swapchain.
#[derive(Clone, Copy)]
pub struct Target {
    pub format: vk::Format,
    pub extent: vk::Extent2D,
    pub srgb: bool,
}

impl Target {
    /// Ambient shadows travel in alpha between passes.
    pub fn deep_alpha(&self) -> bool {
        !matches!(self.format, vk::Format::A2B10G10R10_UNORM_PACK32 | vk::Format::A2R10G10B10_UNORM_PACK32)
    }

    /// None for pictures the effects aren't made for (HDR, layered, protected).
    pub fn new(info: &vk::SwapchainCreateInfoKHR<'_>) -> Option<Self> {
        let srgb = match info.image_format {
            vk::Format::B8G8R8A8_SRGB | vk::Format::R8G8B8A8_SRGB | vk::Format::A8B8G8R8_SRGB_PACK32 => true,
            vk::Format::B8G8R8A8_UNORM
            | vk::Format::R8G8B8A8_UNORM
            | vk::Format::A8B8G8R8_UNORM_PACK32
            | vk::Format::A2B10G10R10_UNORM_PACK32
            | vk::Format::A2R10G10B10_UNORM_PACK32 => false,
            _ => return None,
        };
        let plain = info.image_color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
            && info.image_array_layers == 1
            && !info.flags.contains(vk::SwapchainCreateFlagsKHR::PROTECTED)
            && info.present_mode != vk::PresentModeKHR::SHARED_DEMAND_REFRESH
            && info.present_mode != vk::PresentModeKHR::SHARED_CONTINUOUS_REFRESH;
        plain.then_some(Self { format: info.image_format, extent: info.image_extent, srgb })
    }
}

/// `Params` in `common.wgsl`, rounded up to its alignment.
#[repr(C)]
struct Params([f32; 22]);

const PARAMS_SIZE: u32 = size_of::<Params>() as u32;

pub fn spirv(source: &str) -> Result<Vec<u32>, String> {
    let module = naga::front::wgsl::parse_str(source).map_err(|e| e.emit_to_string(source))?;
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::PUSH_CONSTANT)
        .validate(&module)
        .map_err(|e| e.emit_to_string(source))?;
    let options = naga::back::spv::Options {
        // Vulkan's own way up.
        flags: naga::back::spv::WriterFlags::empty(),
        ..Default::default()
    };
    naga::back::spv::write_vec(&module, &info, &options, None).map_err(|e| e.to_string())
}

/// Memory of the graphics card's own for a picture.
pub unsafe fn back(d: &ash::Device, memory: &vk::PhysicalDeviceMemoryProperties, image: vk::Image) -> Result<vk::DeviceMemory, vk::Result> {
    unsafe {
        let needs = d.get_image_memory_requirements(image);
        let kind = kind(memory, needs.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL).ok_or(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY)?;
        let m = d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(needs.size).memory_type_index(kind), None)?;
        if let Err(e) = d.bind_image_memory(image, m, 0) {
            d.free_memory(m, None);
            return Err(e);
        }
        Ok(m)
    }
}

/// The first kind of memory that has all of `want`, or any that will do.
pub fn kind(memory: &vk::PhysicalDeviceMemoryProperties, bits: u32, want: vk::MemoryPropertyFlags) -> Option<u32> {
    let usable = |i: &u32| bits & (1 << i) != 0;
    let has = |i: &u32| memory.memory_types[*i as usize].property_flags.contains(want);
    let all = 0..memory.memory_type_count;
    all.clone().filter(usable).find(has).or_else(|| all.clone().find(usable))
}

/// What the depth effects get to know for a frame.
pub struct Scene {
    pub view: vk::ImageView,
    pub area: vk::Extent2D,
    pub reversed: bool,
}

/// A picture on its way to a file.
struct Snapshot {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    path: std::path::PathBuf,
    /// Which of the swapchain's pictures it's of.
    of: usize,
}

struct Picture {
    image: vk::Image,
    memory: vk::DeviceMemory,
    /// All sizes, to read from.
    view: vk::ImageView,
    /// Full size, to draw to.
    top: vk::ImageView,
    framebuffer: vk::Framebuffer,
    set: vk::DescriptorSet,
}

struct Shown {
    image: vk::Image,
    view: vk::ImageView,
    framebuffer: vk::Framebuffer,
    commands: vk::CommandBuffer,
    fence: vk::Fence,
    done: vk::Semaphore,
    depth_set: vk::DescriptorSet,
}

/// Sizes of each picture between passes: full, half, quarter…
const MIPS: u32 = 6;

pub struct Effects {
    target: Target,
    render_pass: vk::RenderPass,
    sampler: vk::Sampler,
    set_layout: vk::DescriptorSetLayout,
    depth_layout: vk::DescriptorSetLayout,
    sets: vk::DescriptorPool,
    memory: vk::PhysicalDeviceMemoryProperties,
    snapshot: Option<Snapshot>,
    /// For the menu in the game, once it has been shown.
    painter: Option<crate::paint::Painter>,
    layout: vk::PipelineLayout,
    pipelines: Vec<(Pass, vk::Pipeline)>,
    /// Passes read one and write the other; the last writes the swapchain's.
    /// The third keeps the picture as the game showed it.
    pictures: Vec<Picture>,
    shown: Vec<Shown>,
    pool: vk::CommandPool,
    frame: u32,
}

const COLOR: vk::ImageSubresourceRange =
    vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: vk::REMAINING_MIP_LEVELS, base_array_layer: 0, layer_count: 1 };

fn failed(what: &'static str) -> impl Fn(vk::Result) -> String {
    move |e| format!("{what}: {e}")
}

impl Effects {
    pub unsafe fn new(d: &ash::Device, memory: &vk::PhysicalDeviceMemoryProperties, family: u32, target: Target, images: &[vk::Image]) -> Result<Self, String> {
        let mut e = Self {
            target,
            render_pass: vk::RenderPass::null(),
            sampler: vk::Sampler::null(),
            set_layout: vk::DescriptorSetLayout::null(),
            depth_layout: vk::DescriptorSetLayout::null(),
            memory: *memory,
            snapshot: None,
            painter: None,
            sets: vk::DescriptorPool::null(),
            layout: vk::PipelineLayout::null(),
            pipelines: vec![],
            pictures: vec![],
            shown: vec![],
            pool: vk::CommandPool::null(),
            frame: 0,
        };
        match unsafe { e.build(d, memory, family, images) } {
            Ok(()) => Ok(e),
            Err(why) => {
                // Destroying the parts not made yet is allowed: they're null.
                unsafe { e.destroy(d) };
                Err(why)
            }
        }
    }

    unsafe fn build(&mut self, d: &ash::Device, memory: &vk::PhysicalDeviceMemoryProperties, family: u32, images: &[vk::Image]) -> Result<(), String> {
        unsafe {
            let attachment = [vk::AttachmentDescription::default()
                .format(self.target.format)
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(vk::AttachmentLoadOp::DONT_CARE)
                .store_op(vk::AttachmentStoreOp::STORE)
                .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                .initial_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .final_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)];
            let reference = [vk::AttachmentReference::default().attachment(0).layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)];
            let subpass = [vk::SubpassDescription::default().pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS).color_attachments(&reference)];
            self.render_pass = d
                .create_render_pass(&vk::RenderPassCreateInfo::default().attachments(&attachment).subpasses(&subpass), None)
                .map_err(failed("render pass"))?;
            self.sampler = d
                .create_sampler(
                    &vk::SamplerCreateInfo::default()
                        .mag_filter(vk::Filter::LINEAR)
                        .min_filter(vk::Filter::LINEAR)
                        .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                        .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                        .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE),
                    None,
                )
                .map_err(failed("sampler"))?;
            let binding = |n, t| {
                vk::DescriptorSetLayoutBinding::default().binding(n).descriptor_type(t).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT)
            };
            let bindings = [binding(0, vk::DescriptorType::SAMPLED_IMAGE), binding(1, vk::DescriptorType::SAMPLER)];
            self.set_layout = d
                .create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None)
                .map_err(failed("set layout"))?;
            let sampled = vk::DescriptorType::SAMPLED_IMAGE;
            let extra = [binding(0, sampled), binding(1, sampled), binding(2, sampled)];
            self.depth_layout = d
                .create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&extra), None)
                .map_err(failed("set layout"))?;
            let shown = images.len() as u32;
            let size = |t, n| vk::DescriptorPoolSize::default().ty(t).descriptor_count(n);
            let sizes = [size(vk::DescriptorType::SAMPLED_IMAGE, 3 + 3 * shown), size(vk::DescriptorType::SAMPLER, 3)];
            self.sets = d
                .create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(3 + shown).pool_sizes(&sizes), None)
                .map_err(failed("descriptor pool"))?;
            let stages = vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT;
            let push = [vk::PushConstantRange { stage_flags: stages, offset: 0, size: PARAMS_SIZE }];
            let layouts = [self.set_layout, self.depth_layout];
            self.layout = d
                .create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts).push_constant_ranges(&push), None)
                .map_err(failed("pipeline layout"))?;
            for (pass, text) in PASSES {
                let p = self.pipeline(d, &source(pass, text)).map_err(|e| format!("{pass:?}: {e}"))?;
                self.pipelines.push((pass, p));
            }
            for _ in 0..3 {
                self.picture(d, memory)?;
            }
            self.pool = d
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::default().queue_family_index(family).flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                    None,
                )
                .map_err(failed("command pool"))?;
            for &image in images {
                self.show(d, image)?;
            }
            Ok(())
        }
    }

    unsafe fn pipeline(&self, d: &ash::Device, source: &str) -> Result<vk::Pipeline, String> {
        let code = spirv(source)?;
        unsafe {
            let module = d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&code), None).map_err(failed("shader"))?;
            let stage = |s, name| vk::PipelineShaderStageCreateInfo::default().stage(s).module(module).name(name);
            let stages = [stage(vk::ShaderStageFlags::VERTEX, c"vertex"), stage(vk::ShaderStageFlags::FRAGMENT, c"fragment")];
            let vertex = vk::PipelineVertexInputStateCreateInfo::default();
            let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
            let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
            let raster = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0);
            let samples = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
            let write = [vk::PipelineColorBlendAttachmentState::default().color_write_mask(vk::ColorComponentFlags::RGBA)];
            let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&write);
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

    fn sizes(&self) -> u32 {
        MIPS.min(self.target.extent.width.max(self.target.extent.height).max(1).ilog2() + 1)
    }

    unsafe fn view(&self, d: &ash::Device, image: vk::Image, sizes: u32) -> Result<vk::ImageView, String> {
        let range = vk::ImageSubresourceRange { level_count: sizes, ..COLOR };
        let info = vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D).format(self.target.format).subresource_range(range);
        unsafe { d.create_image_view(&info, None) }.map_err(failed("view"))
    }

    unsafe fn framebuffer(&self, d: &ash::Device, view: vk::ImageView) -> Result<vk::Framebuffer, String> {
        let views = [view];
        let info = vk::FramebufferCreateInfo::default()
            .render_pass(self.render_pass)
            .attachments(&views)
            .width(self.target.extent.width)
            .height(self.target.extent.height)
            .layers(1);
        unsafe { d.create_framebuffer(&info, None) }.map_err(failed("framebuffer"))
    }

    /// One of the two pictures between passes.
    unsafe fn picture(&mut self, d: &ash::Device, memory: &vk::PhysicalDeviceMemoryProperties) -> Result<(), String> {
        unsafe {
            let info = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(self.target.format)
                .extent(self.target.extent.into())
                .mip_levels(self.sizes())
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .tiling(vk::ImageTiling::OPTIMAL)
                .usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC);
            // Kept from the start, so a failure further down still frees it.
            self.pictures.push(Picture {
                image: d.create_image(&info, None).map_err(failed("image"))?,
                memory: vk::DeviceMemory::null(),
                view: vk::ImageView::null(),
                top: vk::ImageView::null(),
                framebuffer: vk::Framebuffer::null(),
                set: vk::DescriptorSet::null(),
            });
            let at = self.pictures.len() - 1;
            let image = self.pictures[at].image;
            self.pictures[at].memory = back(d, memory, image).map_err(failed("memory"))?;
            self.pictures[at].view = self.view(d, image, self.sizes())?;
            self.pictures[at].top = self.view(d, image, 1)?;
            self.pictures[at].framebuffer = self.framebuffer(d, self.pictures[at].top)?;
            let layouts = [self.set_layout];
            let set = d
                .allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(self.sets).set_layouts(&layouts))
                .map_err(failed("descriptor set"))?[0];
            self.pictures[at].set = set;
            let image = [vk::DescriptorImageInfo::default().image_view(self.pictures[at].view).image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
            let sampler = [vk::DescriptorImageInfo::default().sampler(self.sampler)];
            let write = |n, t| vk::WriteDescriptorSet::default().dst_set(set).dst_binding(n).descriptor_type(t);
            d.update_descriptor_sets(
                &[write(0, vk::DescriptorType::SAMPLED_IMAGE).image_info(&image), write(1, vk::DescriptorType::SAMPLER).image_info(&sampler)],
                &[],
            );
            Ok(())
        }
    }

    /// What one of the swapchain's own pictures needs.
    unsafe fn show(&mut self, d: &ash::Device, image: vk::Image) -> Result<(), String> {
        unsafe {
            self.shown.push(Shown {
                image,
                view: vk::ImageView::null(),
                framebuffer: vk::Framebuffer::null(),
                commands: vk::CommandBuffer::null(),
                fence: vk::Fence::null(),
                done: vk::Semaphore::null(),
                depth_set: vk::DescriptorSet::null(),
            });
            let at = self.shown.len() - 1;
            self.shown[at].view = self.view(d, image, 1)?;
            self.shown[at].framebuffer = self.framebuffer(d, self.shown[at].view)?;
            let info = vk::CommandBufferAllocateInfo::default().command_pool(self.pool).command_buffer_count(1);
            let commands = d.allocate_command_buffers(&info).map_err(failed("commands"))?[0];
            // Made below the loader, so it lacks the loader's table that any
            // layer after this one looks it up by.
            *(commands.as_raw() as *mut usize) = *(d.handle().as_raw() as *const usize);
            self.shown[at].commands = commands;
            self.shown[at].fence =
                d.create_fence(&vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED), None).map_err(failed("fence"))?;
            let layouts = [self.depth_layout];
            self.shown[at].depth_set = d
                .allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(self.sets).set_layouts(&layouts))
                .map_err(failed("descriptor set"))?[0];
            self.shown[at].done = d.create_semaphore(&vk::SemaphoreCreateInfo::default(), None).map_err(failed("semaphore"))?;
            Ok(())
        }
    }

    pub unsafe fn draw(&mut self, d: &ash::Device, queue: vk::Queue, index: usize, waits: &[vk::Semaphore], config: &Config, passes: &[Pass], scene: Option<&Scene>, world: Option<vk::ImageView>, top: f32, mut chain: Option<&mut crate::reshade::run::Chain>, menu: Option<crate::overlay::Drawing>, snapshot: Option<std::path::PathBuf>) -> Result<vk::Semaphore, String> {
        unsafe {
            let fence = self.shown.get(index).ok_or("the game showed a picture that isn't there")?.fence;
            // Drawn with this picture's own commands last time round.
            d.wait_for_fences(&[fence], true, 1_000_000_000).map_err(failed("waiting for the last frame"))?;
            if self.snapshot.as_ref().is_some_and(|s| s.of == index) {
                self.finish_snapshot(d);
            }
            if let (Some(path), None) = (snapshot, &self.snapshot) {
                self.snapshot = self.start_snapshot(d, path, index).map_err(|e| eprintln!("ruvai-fx: no snapshot: {e}")).ok();
            }
            let s = &self.shown[index];
            let bind = |n, view| {
                let image = [vk::DescriptorImageInfo::default().image_view(view).image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
                let write = vk::WriteDescriptorSet::default().dst_set(s.depth_set).dst_binding(n).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&image);
                d.update_descriptor_sets(&[write], &[]);
            };
            if let Some(world) = world {
                bind(1, world);
                bind(2, self.pictures[2].view);
            }
            if let Some(scene) = scene {
                bind(0, scene.view);
            }
            let c = s.commands;
            d.begin_command_buffer(c, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)).map_err(failed("commands"))?;

            use vk::{AccessFlags as A, ImageLayout as L, PipelineStageFlags as S};
            let turn = |image, from: (S, A, L), to: (S, A, L)| {
                let b = vk::ImageMemoryBarrier::default()
                    .image(image)
                    .src_access_mask(from.1)
                    .old_layout(from.2)
                    .dst_access_mask(to.1)
                    .new_layout(to.2)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .subresource_range(COLOR);
                d.cmd_pipeline_barrier(c, from.0, to.0, vk::DependencyFlags::empty(), &[], &[], &[b]);
            };
            let read = (S::FRAGMENT_SHADER, A::SHADER_READ, L::SHADER_READ_ONLY_OPTIMAL);
            let write = (S::COLOR_ATTACHMENT_OUTPUT, A::COLOR_ATTACHMENT_WRITE, L::COLOR_ATTACHMENT_OPTIMAL);
            let copy_from = (S::TRANSFER, A::TRANSFER_READ, L::TRANSFER_SRC_OPTIMAL);
            let copy_to = (S::TRANSFER, A::TRANSFER_WRITE, L::TRANSFER_DST_OPTIMAL);
            // The frame before may still be using the pictures between passes.
            let unused = (S::ALL_COMMANDS, A::MEMORY_WRITE, L::UNDEFINED);

            turn(s.image, (S::ALL_COMMANDS, A::MEMORY_WRITE, L::PRESENT_SRC_KHR), copy_from);
            turn(self.pictures[0].image, unused, copy_to);
            let layer = vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 };
            let whole = vk::ImageCopy::default().src_subresource(layer).dst_subresource(layer).extent(self.target.extent.into());
            d.cmd_copy_image(c, s.image, L::TRANSFER_SRC_OPTIMAL, self.pictures[0].image, L::TRANSFER_DST_OPTIMAL, &[whole]);
            turn(self.pictures[0].image, copy_to, read);
            if world.is_some() {
                turn(self.pictures[2].image, unused, copy_to);
                d.cmd_copy_image(c, s.image, L::TRANSFER_SRC_OPTIMAL, self.pictures[2].image, L::TRANSFER_DST_OPTIMAL, &[whole]);
                turn(self.pictures[2].image, copy_to, read);
            }

            let area = vk::Rect2D { offset: vk::Offset2D::default(), extent: self.target.extent };
            let (w, h) = (area.extent.width as f32, area.extent.height as f32);
            d.cmd_set_viewport(c, 0, &[vk::Viewport { x: 0.0, y: 0.0, width: w, height: h, min_depth: 0.0, max_depth: 1.0 }]);
            d.cmd_set_scissor(c, 0, &[area]);
            self.frame = (self.frame + 1) % 1024;
            let params = Params([
                w,
                h,
                if self.target.srgb { 1.0 } else { 0.0 },
                config.sharpen,
                config.brightness,
                config.contrast,
                config.saturation,
                config.gamma,
                config.vibrance,
                config.temperature,
                config.vignette,
                config.grain,
                self.frame as f32,
                config.bloom,
                config.ao,
                config.reflect,
                config.dof,
                top,
                scene.map_or(0.0, |s| if s.reversed { 1.0 } else { 0.0 }),
                // Aligned to 8 bytes, as WGSL wants a pair.
                0.0,
                scene.map_or(1.0, |s| s.area.width as f32),
                scene.map_or(1.0, |s| s.area.height as f32),
            ]);
            let bytes = std::slice::from_raw_parts((&raw const params).cast::<u8>(), size_of::<Params>());
            d.cmd_push_constants(c, self.layout, vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT, 0, bytes);

            let mut menu = menu;
            for (n, pass) in passes.iter().enumerate() {
                let input = &self.pictures[n % 2];
                let output = (n + 1 < passes.len()).then(|| &self.pictures[(n + 1) % 2]);
                let (image, framebuffer) = output.map_or((s.image, s.framebuffer), |p| (p.image, p.framebuffer));
                if *pass == Pass::Reshade {
                    if let Some(chain) = chain.as_deref_mut() {
                        turn(input.image, read, copy_from);
                        turn(image, unused, copy_to);
                        chain.record(c, index, input.image, image, scene, top);
                        turn(input.image, copy_from, read);
                        turn(image, copy_to, read);
                        d.cmd_set_viewport(c, 0, &[vk::Viewport { x: 0.0, y: 0.0, width: w, height: h, min_depth: 0.0, max_depth: 1.0 }]);
                        d.cmd_set_scissor(c, 0, &[area]);
                    }
                    // Its layouts aren't these, so the numbers are gone.
                    d.cmd_push_constants(c, self.layout, vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT, 0, bytes);
                    continue;
                }
                if pass.wants_mips() {
                    self.shrink(d, c, input.image);
                }
                match output {
                    Some(_) => turn(image, unused, write),
                    None => turn(image, copy_from, write),
                }
                d.cmd_begin_render_pass(
                    c,
                    &vk::RenderPassBeginInfo::default().render_pass(self.render_pass).framebuffer(framebuffer).render_area(area),
                    vk::SubpassContents::INLINE,
                );
                let pipeline = self.pipelines.iter().find(|(p, _)| p == pass).ok_or("no such effect")?.1;
                d.cmd_bind_pipeline(c, vk::PipelineBindPoint::GRAPHICS, pipeline);
                d.cmd_bind_descriptor_sets(c, vk::PipelineBindPoint::GRAPHICS, self.layout, 0, &[input.set], &[]);
                if pass.wants_depth() || pass.wants_world() {
                    d.cmd_bind_descriptor_sets(c, vk::PipelineBindPoint::GRAPHICS, self.layout, 1, &[s.depth_set], &[]);
                }
                d.cmd_draw(c, 3, 1, 0, 0);
                d.cmd_end_render_pass(c);
                if let (None, Some(menu)) = (output, menu.take_if(|_| output.is_none())) {
                    let framebuffer = s.framebuffer;
                    if self.painter.is_none() {
                        self.painter = Some(crate::paint::Painter::new(d, &self.memory, self.target, self.shown.len())?);
                    }
                    self.painter.as_mut().unwrap().record(d, c, index, framebuffer, menu)?;
                }
                match output {
                    Some(_) => turn(image, write, read),
                    None => {
                        if let Some(shot) = self.snapshot.as_ref().filter(|s| s.of == index) {
                            turn(image, write, copy_from);
                            let part = vk::BufferImageCopy::default().image_subresource(layer).image_extent(self.target.extent.into());
                            d.cmd_copy_image_to_buffer(c, image, L::TRANSFER_SRC_OPTIMAL, shot.buffer, &[part]);
                            turn(image, copy_from, (S::BOTTOM_OF_PIPE, A::empty(), L::PRESENT_SRC_KHR));
                        } else {
                            turn(image, write, (S::BOTTOM_OF_PIPE, A::empty(), L::PRESENT_SRC_KHR));
                        }
                    }
                }
            }
            d.end_command_buffer(c).map_err(failed("commands"))?;

            let stages = vec![S::ALL_COMMANDS; waits.len()];
            let (commands, done) = ([c], [s.done]);
            let submit = vk::SubmitInfo::default().wait_semaphores(waits).wait_dst_stage_mask(&stages).command_buffers(&commands).signal_semaphores(&done);
            d.reset_fences(&[s.fence]).map_err(failed("fence"))?;
            d.queue_submit(queue, &[submit], s.fence).map_err(failed("submit"))?;
            Ok(s.done)
        }
    }

    /// Fill in a picture's smaller sizes from its full one. It's ready to be
    /// read before and after.
    unsafe fn shrink(&self, d: &ash::Device, c: vk::CommandBuffer, image: vk::Image) {
        use vk::{AccessFlags as A, ImageLayout as L, PipelineStageFlags as S};
        let turn = |level: u32, from: (S, A, L), to: (S, A, L)| {
            let b = vk::ImageMemoryBarrier::default()
                .image(image)
                .src_access_mask(from.1)
                .old_layout(from.2)
                .dst_access_mask(to.1)
                .new_layout(to.2)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .subresource_range(vk::ImageSubresourceRange { base_mip_level: level, level_count: 1, ..COLOR });
            unsafe { d.cmd_pipeline_barrier(c, from.0, to.0, vk::DependencyFlags::empty(), &[], &[], &[b]) };
        };
        let read = (S::FRAGMENT_SHADER, A::SHADER_READ, L::SHADER_READ_ONLY_OPTIMAL);
        let from = (S::TRANSFER, A::TRANSFER_READ, L::TRANSFER_SRC_OPTIMAL);
        let to = (S::TRANSFER, A::TRANSFER_WRITE, L::TRANSFER_DST_OPTIMAL);
        let size = |level: u32| vk::Offset3D {
            x: (self.target.extent.width >> level).max(1) as i32,
            y: (self.target.extent.height >> level).max(1) as i32,
            z: 1,
        };
        let at = |level| vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: level, base_array_layer: 0, layer_count: 1 };
        turn(0, read, from);
        for level in 1..self.sizes() {
            turn(level, (S::FRAGMENT_SHADER, A::empty(), L::UNDEFINED), to);
            let blit = vk::ImageBlit::default()
                .src_subresource(at(level - 1))
                .src_offsets([vk::Offset3D::default(), size(level - 1)])
                .dst_subresource(at(level))
                .dst_offsets([vk::Offset3D::default(), size(level)]);
            unsafe { d.cmd_blit_image(c, image, L::TRANSFER_SRC_OPTIMAL, image, L::TRANSFER_DST_OPTIMAL, &[blit], vk::Filter::LINEAR) };
            turn(level, to, from);
        }
        for level in 0..self.sizes() {
            turn(level, from, read);
        }
    }

    unsafe fn start_snapshot(&self, d: &ash::Device, path: std::path::PathBuf, of: usize) -> Result<Snapshot, String> {
        let bytes = self.target.extent.width as u64 * self.target.extent.height as u64 * 4;
        unsafe {
            let buffer = d.create_buffer(&vk::BufferCreateInfo::default().size(bytes).usage(vk::BufferUsageFlags::TRANSFER_DST), None).map_err(failed("buffer"))?;
            let needs = d.get_buffer_memory_requirements(buffer);
            let want = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
            let memory = kind(&self.memory, needs.memory_type_bits, want | vk::MemoryPropertyFlags::HOST_CACHED)
                .filter(|k| self.memory.memory_types[*k as usize].property_flags.contains(want))
                .or_else(|| kind(&self.memory, needs.memory_type_bits, want))
                .ok_or(vk::Result::ERROR_OUT_OF_HOST_MEMORY)
                .and_then(|k| d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(needs.size).memory_type_index(k), None));
            let memory = memory.map_err(|e| {
                d.destroy_buffer(buffer, None);
                e.to_string()
            })?;
            let shot = Snapshot { buffer, memory, path, of };
            if let Err(e) = d.bind_buffer_memory(buffer, memory, 0) {
                drop_snapshot(d, &shot);
                return Err(e.to_string());
            }
            Ok(shot)
        }
    }

    /// The copy is done: write it out.
    unsafe fn finish_snapshot(&mut self, d: &ash::Device) {
        let Some(shot) = self.snapshot.take() else { return };
        let (w, h) = (self.target.extent.width, self.target.extent.height);
        if let Ok(p) = unsafe { d.map_memory(shot.memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()) } {
            let raw = unsafe { std::slice::from_raw_parts(p.cast::<u8>(), (w * h * 4) as usize) }.to_vec();
            let format = self.target.format;
            let path = shot.path.clone();
            // Off the game's thread: turning millions of pixels round takes a moment.
            std::thread::spawn(move || {
                let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
                for px in raw.chunks_exact(4) {
                    out.extend(match format {
                        vk::Format::B8G8R8A8_UNORM | vk::Format::B8G8R8A8_SRGB => [px[2], px[1], px[0]],
                        vk::Format::A2B10G10R10_UNORM_PACK32 | vk::Format::A2R10G10B10_UNORM_PACK32 => {
                            let v = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
                            let c = [(v >> 2) as u8, (v >> 12) as u8, (v >> 22) as u8];
                            if format == vk::Format::A2B10G10R10_UNORM_PACK32 { c } else { [c[2], c[1], c[0]] }
                        }
                        _ => [px[0], px[1], px[2]],
                    });
                }
                // Under its name only once it's whole.
                let part = path.with_extension("part");
                if let Err(e) = std::fs::write(&part, out).and_then(|()| std::fs::rename(&part, &path)) {
                    eprintln!("ruvai-fx: couldn't save the snapshot: {e}");
                }
            });
        }
        unsafe { drop_snapshot(d, &shot) };
    }

    pub unsafe fn destroy(self, d: &ash::Device) {
        unsafe {
            let fences: Vec<_> = self.shown.iter().map(|s| s.fence).filter(|f| !f.is_null()).collect();
            if !fences.is_empty() {
                let _ = d.wait_for_fences(&fences, true, 1_000_000_000);
            }
            for s in &self.shown {
                d.destroy_semaphore(s.done, None);
                d.destroy_fence(s.fence, None);
                d.destroy_framebuffer(s.framebuffer, None);
                d.destroy_image_view(s.view, None);
            }
            d.destroy_command_pool(self.pool, None);
            if let Some(p) = self.painter {
                p.destroy(d);
            }
            for p in &self.pictures {
                d.destroy_framebuffer(p.framebuffer, None);
                d.destroy_image_view(p.view, None);
                d.destroy_image_view(p.top, None);
                d.destroy_image(p.image, None);
                d.free_memory(p.memory, None);
            }
            for (_, p) in &self.pipelines {
                d.destroy_pipeline(*p, None);
            }
            d.destroy_pipeline_layout(self.layout, None);
            d.destroy_descriptor_pool(self.sets, None);
            if let Some(s) = &self.snapshot {
                drop_snapshot(d, s);
            }
            d.destroy_descriptor_set_layout(self.depth_layout, None);
            d.destroy_descriptor_set_layout(self.set_layout, None);
            d.destroy_sampler(self.sampler, None);
            d.destroy_render_pass(self.render_pass, None);
        }
    }
}

unsafe fn drop_snapshot(d: &ash::Device, s: &Snapshot) {
    unsafe {
        d.destroy_buffer(s.buffer, None);
        d.free_memory(s.memory, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_effect_compiles() {
        for (pass, text) in PASSES {
            let code = spirv(&source(pass, text)).unwrap_or_else(|e| panic!("{pass:?}: {e}"));
            assert_eq!(code[0], 0x0723_0203);
        }
    }

    #[test]
    fn only_the_effects_in_use_run() {
        assert!(passes(&Config::default(), true, true, false).is_empty());
        let c = Config { fxaa: true, reflect: 0.5, ao: 0.5, sharpen: 0.5, grain: 0.1, ..Config::default() };
        assert_eq!(passes(&c, false, false, false), [Pass::Fxaa, Pass::Sharpen, Pass::Colour]);
        assert_eq!(passes(&c, true, false, false), [Pass::Fxaa, Pass::Ao, Pass::AoApply, Pass::Reflect, Pass::Sharpen, Pass::Colour]);
        assert!(passes(&Config { enabled: false, ..c.clone() }, true, true, true).is_empty());
        let v = passes(&c, true, true, false);
        assert_eq!((v.first(), v.last()), (Some(&Pass::World), Some(&Pass::MenusBack)));
        assert_eq!(passes(&Config { clean_menus: false, ..c }, true, true, false)[0], Pass::Fxaa);
        assert_eq!(passes(&Config::default(), true, false, true), [Pass::Reshade, Pass::Plain]);
        assert_eq!(passes(&Config::default(), true, true, true), [Pass::World, Pass::Reshade, Pass::MenusBack]);
    }
}
