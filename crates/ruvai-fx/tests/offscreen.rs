//! The layer in the real Vulkan loader, on a surface no screen shows: draw a
//! known picture, present it, and read back what would have been seen.

use ash::vk;
use std::path::{Path, PathBuf};
use std::time::Duration;

const W: u32 = 64;
const H: u32 = 32;
/// Left and right halves of the picture, as BGRA bytes.
const DARK: [u8; 4] = [90, 60, 50, 255];
const LIGHT: [u8; 4] = [120, 160, 200, 255];

/// The newest build of the layer: where Cargo keeps it has changed over time.
fn library() -> PathBuf {
    fn look(dir: &Path, found: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                look(&p, found);
            } else if e.file_name().to_string_lossy().starts_with("libruvai_fx") && p.extension().is_some_and(|x| x == "so") {
                found.push(p);
            }
        }
    }
    let exe = std::env::current_exe().unwrap();
    let profile = exe.ancestors().find(|d| d.join(".cargo-lock").exists() || d.join("deps").is_dir()).unwrap();
    let mut found = vec![];
    look(profile, &mut found);
    found.into_iter().max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok()).expect("the layer's library")
}

struct Shown {
    pixels: Vec<[u8; 4]>,
}

impl Shown {
    fn at(&self, x: u32, y: u32) -> [u8; 4] {
        self.pixels[(y * W + x) as usize]
    }
}

struct Game {
    d: ash::Device,
    sc: ash::khr::swapchain::Device,
    queue: vk::Queue,
    chain: vk::SwapchainKHR,
    images: Vec<vk::Image>,
    c: vk::CommandBuffer,
    fence: vk::Fence,
    drawn: vk::Semaphore,
    download: vk::Buffer,
    seen: *const [u8; 4],
    depth: vk::Image,
    depth_view: vk::ImageView,
    /// The older way of drawing, as Android games do it.
    pass: Option<(vk::RenderPass, vk::Framebuffer)>,
    last: Last,
}

/// Drawing the world with one triangle and a menu over it, as Roblox's last
/// pass does: straight to the window's images in the older way, or to an image
/// of the game's own that is then copied over.
struct Last {
    pipeline: vk::Pipeline,
    layout: vk::PipelineLayout,
    module: vk::ShaderModule,
    pass: vk::RenderPass,
    framebuffers: Vec<vk::Framebuffer>,
    views: Vec<vk::ImageView>,
    /// The game's own image.
    own: Option<(vk::Image, vk::DeviceMemory, vk::ImageView)>,
    /// Where it stops on its way to the window.
    between: Option<Corners>,
}

/// The Mac runtime's last step: the picture is copied into one image, and a
/// compute shader writes it to another (rounding the window's corners, there).
struct Corners {
    images: [(vk::Image, vk::DeviceMemory, vk::ImageView); 2],
    set_layout: vk::DescriptorSetLayout,
    pool: vk::DescriptorPool,
    set: vk::DescriptorSet,
    layout: vk::PipelineLayout,
    module: vk::ShaderModule,
    pipeline: vk::Pipeline,
}

const CORNERS: &str = "
@group(0) @binding(0) var before: texture_storage_2d<rgba8unorm, read>;
@group(0) @binding(1) var after: texture_storage_2d<rgba8unorm, write>;
@compute @workgroup_size(8, 8) fn c(@builtin(global_invocation_id) at: vec3<u32>) {
    textureStore(after, vec2<i32>(at.xy), textureLoad(before, vec2<i32>(at.xy)));
}";

fn spirv(source: &str) -> Vec<u32> {
    let module = naga::front::wgsl::parse_str(source).unwrap();
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).unwrap();
    let options = naga::back::spv::Options { flags: naga::back::spv::WriterFlags::empty(), ..Default::default() };
    naga::back::spv::write_vec(&module, &info, &options, None).unwrap()
}

unsafe fn corners(d: &ash::Device, images: [(vk::Image, vk::DeviceMemory, vk::ImageView); 2]) -> Corners {
    unsafe {
        let b = |n| vk::DescriptorSetLayoutBinding::default().binding(n).descriptor_type(vk::DescriptorType::STORAGE_IMAGE).descriptor_count(1).stage_flags(vk::ShaderStageFlags::COMPUTE);
        let set_layout = d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&[b(0), b(1)]), None).unwrap();
        let sizes = [vk::DescriptorPoolSize { ty: vk::DescriptorType::STORAGE_IMAGE, descriptor_count: 2 }];
        let pool = d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes), None).unwrap();
        let layouts = [set_layout];
        let set = d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&layouts)).unwrap()[0];
        let layout = d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts), None).unwrap();
        let module = d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&spirv(CORNERS)), None).unwrap();
        let stage = vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(module).name(c"c");
        let pipeline = d.create_compute_pipelines(vk::PipelineCache::null(), &[vk::ComputePipelineCreateInfo::default().stage(stage).layout(layout)], None).unwrap()[0];
        Corners { images, set_layout, pool, set, layout, module, pipeline }
    }
}

/// The menu, and its colour in 0 to 1 (whole, so sRGB leaves it alone).
const MENU: [std::ops::Range<u32>; 2] = [20..26, 6..12];
const MENU_IS: [u8; 4] = [255, 0, 255, 255];

const WORLD: &str = "
@vertex fn v(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0);
}
fn out(c: vec3<f32>, srgb: bool) -> vec4<f32> {
    let v = c / 255.0;
    return vec4<f32>(select(v, pow((v + 0.055) / 1.055, vec3<f32>(2.4)), srgb), 1.0);
}
@fragment fn f(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    return out(select(vec3<f32>(200.0, 160.0, 120.0), vec3<f32>(50.0, 60.0, 90.0), p.x < 32.0), SRGB);
}";

unsafe fn last(i: &ash::Instance, physical: vk::PhysicalDevice, d: &ash::Device, format: vk::Format, older: bool, images: &[vk::Image]) -> Last {
    let color = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };
    let extent = vk::Extent3D { width: W, height: H, depth: 1 };
    unsafe {
        let view = |image| d.create_image_view(&vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D).format(format).subresource_range(color), None).unwrap();
        let a = [vk::AttachmentDescription::default()
            .format(format)
            .samples(vk::SampleCountFlags::TYPE_1)
            .load_op(vk::AttachmentLoadOp::DONT_CARE)
            .store_op(vk::AttachmentStoreOp::STORE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .final_layout(vk::ImageLayout::PRESENT_SRC_KHR)];
        let r = [vk::AttachmentReference::default().attachment(0).layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)];
        let s = [vk::SubpassDescription::default().color_attachments(&r)];
        let pass = d.create_render_pass(&vk::RenderPassCreateInfo::default().attachments(&a).subpasses(&s), None).unwrap();
        let (mut views, mut framebuffers, mut own, mut between) = (vec![], vec![], None, None);
        if older {
            for &image in images {
                let v = [view(image)];
                views.push(v[0]);
                framebuffers.push(d.create_framebuffer(&vk::FramebufferCreateInfo::default().render_pass(pass).attachments(&v).width(W).height(H).layers(1), None).unwrap());
            }
        } else {
            let make = |format, usage| {
                let info = vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(format)
                    .extent(extent)
                    .mip_levels(1)
                    .array_layers(1)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .usage(usage | vk::ImageUsageFlags::TRANSFER_SRC);
                let image = d.create_image(&info, None).unwrap();
                let needs = d.get_image_memory_requirements(image);
                let m = d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(needs.size).memory_type_index(needs.memory_type_bits.trailing_zeros()), None).unwrap();
                d.bind_image_memory(image, m, 0).unwrap();
                (image, m)
            };
            let (image, m) = make(format, vk::ImageUsageFlags::COLOR_ATTACHMENT);
            // Only ever copied to and from, as the Mac runtime's are.
            let rgba = vk::Format::R8G8B8A8_UNORM;
            let two = [(), ()].map(|()| {
                let (image, m) = make(rgba, vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::STORAGE);
                let info = vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D).format(rgba).subresource_range(color);
                (image, m, d.create_image_view(&info, None).unwrap())
            });
            between = Some(corners(d, two));
            own = Some((image, m, view(image)));
        }
        let _ = (i, physical);
        let source = WORLD.replace("SRGB", if format == vk::Format::B8G8R8A8_SRGB { "true" } else { "false" });
        let module = naga::front::wgsl::parse_str(&source).unwrap();
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).unwrap();
        let options = naga::back::spv::Options { flags: naga::back::spv::WriterFlags::empty(), ..Default::default() };
        let code = naga::back::spv::write_vec(&module, &info, &options, None).unwrap();
        let module = d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&code), None).unwrap();
        let layout = d.create_pipeline_layout(&Default::default(), None).unwrap();
        let stage = |s, name| vk::PipelineShaderStageCreateInfo::default().stage(s).module(module).name(name);
        let stages = [stage(vk::ShaderStageFlags::VERTEX, c"v"), stage(vk::ShaderStageFlags::FRAGMENT, c"f")];
        let vertex = vk::PipelineVertexInputStateCreateInfo::default();
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
        let area = [vk::Rect2D { offset: Default::default(), extent: vk::Extent2D { width: W, height: H } }];
        let port = [vk::Viewport { x: 0.0, y: 0.0, width: W as f32, height: H as f32, min_depth: 0.0, max_depth: 1.0 }];
        let viewport = vk::PipelineViewportStateCreateInfo::default().viewports(&port).scissors(&area);
        let raster = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0);
        let samples = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let write = [vk::PipelineColorBlendAttachmentState::default().color_write_mask(vk::ColorComponentFlags::RGBA)];
        let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&write);
        let formats = [format];
        let mut rendering = vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
        let mut p = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&vertex)
            .input_assembly_state(&assembly)
            .viewport_state(&viewport)
            .rasterization_state(&raster)
            .multisample_state(&samples)
            .color_blend_state(&blend)
            .layout(layout);
        p = if older { p.render_pass(pass) } else { p.push_next(&mut rendering) };
        let pipeline = d.create_graphics_pipelines(vk::PipelineCache::null(), &[p], None).unwrap()[0];
        Last { pipeline, layout, module, pass, framebuffers, views, own, between }
    }
}

/// Roblox's way round: near is 1, the sky is 0. A floor running away from the
/// viewer below, and a wall standing on it 12 studs off.
fn scene(y: u32) -> f32 {
    let c = (y as f32 + 0.5 - H as f32 / 2.0) / (H as f32 / 2.0);
    let floor = 3.0 / (c * 0.7).max(0.001);
    0.5 / floor.min(12.0)
}

impl Game {
    unsafe fn acquire(&self) -> usize {
        unsafe {
            let (i, _) = self.sc.acquire_next_image(self.chain, 5_000_000_000, vk::Semaphore::null(), self.fence).unwrap();
            self.d.wait_for_fences(&[self.fence], true, 5_000_000_000).unwrap();
            self.d.reset_fences(&[self.fence]).unwrap();
            i as usize
        }
    }

    unsafe fn run(&self, signal: &[vk::Semaphore], record: impl Fn(vk::CommandBuffer)) {
        unsafe {
            self.d.begin_command_buffer(self.c, &vk::CommandBufferBeginInfo::default()).unwrap();
            record(self.c);
            self.d.end_command_buffer(self.c).unwrap();
            let c = [self.c];
            self.d.queue_submit(self.queue, &[vk::SubmitInfo::default().command_buffers(&c).signal_semaphores(signal)], self.fence).unwrap();
            self.d.wait_for_fences(&[self.fence], true, 5_000_000_000).unwrap();
            self.d.reset_fences(&[self.fence]).unwrap();
        }
    }

    unsafe fn turn(&self, c: vk::CommandBuffer, image: vk::Image, from: vk::ImageLayout, to: vk::ImageLayout) {
        let range = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };
        let any = vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE;
        let b = vk::ImageMemoryBarrier::default().image(image).old_layout(from).new_layout(to).src_access_mask(any).dst_access_mask(any).subresource_range(range);
        let all = vk::PipelineStageFlags::ALL_COMMANDS;
        unsafe { self.d.cmd_pipeline_barrier(c, all, all, vk::DependencyFlags::empty(), &[], &[], &[b]) }
    }

    /// Show the picture until its image comes round again, then read it.
    unsafe fn frame(&self) -> Shown {
        let layer = vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 };
        let whole = [vk::BufferImageCopy::default().image_subresource(layer).image_extent(vk::Extent3D { width: W, height: H, depth: 1 })];
        use vk::ImageLayout as L;
        let mut first = None;
        for _ in 0..12 {
            unsafe {
                let i = self.acquire();
                let image = self.images[i];
                if first == Some(i) {
                    self.run(&[], |c| {
                        self.turn(c, image, L::PRESENT_SRC_KHR, L::TRANSFER_SRC_OPTIMAL);
                        self.d.cmd_copy_image_to_buffer(c, image, L::TRANSFER_SRC_OPTIMAL, self.download, &whole);
                        self.turn(c, image, L::TRANSFER_SRC_OPTIMAL, L::PRESENT_SRC_KHR);
                    });
                    let pixels = std::slice::from_raw_parts(self.seen, (W * H) as usize).to_vec();
                    self.show(i);
                    return Shown { pixels };
                }
                first.get_or_insert(i);
                self.show(i);
            }
        }
        panic!("the image never came round again");
    }

    unsafe fn draw_last(&self, c: vk::CommandBuffer, i: usize) {
        use vk::ImageLayout as L;
        let area = vk::Rect2D { offset: Default::default(), extent: vk::Extent2D { width: W, height: H } };
        let l = &self.last;
        unsafe {
            match &l.own {
                Some((image, _, view)) => {
                    self.turn(c, *image, L::UNDEFINED, L::COLOR_ATTACHMENT_OPTIMAL);
                    let a = [vk::RenderingAttachmentInfo::default().image_view(*view).image_layout(L::COLOR_ATTACHMENT_OPTIMAL).load_op(vk::AttachmentLoadOp::DONT_CARE).store_op(vk::AttachmentStoreOp::STORE)];
                    self.d.cmd_begin_rendering(c, &vk::RenderingInfo::default().render_area(area).layer_count(1).color_attachments(&a));
                }
                None => {
                    let begin = vk::RenderPassBeginInfo::default().render_pass(l.pass).framebuffer(l.framebuffers[i]).render_area(area);
                    self.d.cmd_begin_render_pass(c, &begin, vk::SubpassContents::INLINE);
                }
            }
            self.d.cmd_bind_pipeline(c, vk::PipelineBindPoint::GRAPHICS, l.pipeline);
            self.d.cmd_draw(c, 3, 1, 0, 0);
            let menu = vk::ClearRect {
                rect: vk::Rect2D {
                    offset: vk::Offset2D { x: MENU[0].start as i32, y: MENU[1].start as i32 },
                    extent: vk::Extent2D { width: MENU[0].len() as u32, height: MENU[1].len() as u32 },
                },
                base_array_layer: 0,
                layer_count: 1,
            };
            let pink = vk::ClearValue { color: vk::ClearColorValue { float32: [1.0, 0.0, 1.0, 1.0] } };
            self.d.cmd_clear_attachments(c, &[vk::ClearAttachment { aspect_mask: vk::ImageAspectFlags::COLOR, color_attachment: 0, clear_value: pink }], &[menu]);
            match &l.own {
                Some((image, ..)) => {
                    self.d.cmd_end_rendering(c);
                    self.turn(c, *image, L::COLOR_ATTACHMENT_OPTIMAL, L::TRANSFER_SRC_OPTIMAL);
                    self.turn(c, self.images[i], L::UNDEFINED, L::TRANSFER_DST_OPTIMAL);
                    let layer = vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 };
                    let far = [vk::Offset3D::default(), vk::Offset3D { x: W as i32, y: H as i32, z: 1 }];
                    let blit = vk::ImageBlit::default().src_subresource(layer).src_offsets(far).dst_subresource(layer).dst_offsets(far);
                    let k = l.between.as_ref().unwrap();
                    let [(between, _, read), (out, _, written)] = k.images;
                    self.turn(c, between, L::UNDEFINED, L::TRANSFER_DST_OPTIMAL);
                    self.d.cmd_blit_image(c, *image, L::TRANSFER_SRC_OPTIMAL, between, L::TRANSFER_DST_OPTIMAL, &[blit], vk::Filter::NEAREST);
                    self.turn(c, between, L::TRANSFER_DST_OPTIMAL, L::GENERAL);
                    self.turn(c, out, L::UNDEFINED, L::GENERAL);
                    let info = |view| [vk::DescriptorImageInfo::default().image_view(view).image_layout(L::GENERAL)];
                    let (read, written) = (info(read), info(written));
                    let write = |n| vk::WriteDescriptorSet::default().dst_set(k.set).dst_binding(n).descriptor_type(vk::DescriptorType::STORAGE_IMAGE);
                    self.d.update_descriptor_sets(&[write(0).image_info(&read), write(1).image_info(&written)], &[]);
                    self.d.cmd_bind_pipeline(c, vk::PipelineBindPoint::COMPUTE, k.pipeline);
                    self.d.cmd_bind_descriptor_sets(c, vk::PipelineBindPoint::COMPUTE, k.layout, 0, &[k.set], &[]);
                    self.d.cmd_dispatch(c, W.div_ceil(8), H.div_ceil(8), 1);
                    self.turn(c, out, L::GENERAL, L::TRANSFER_SRC_OPTIMAL);
                    self.d.cmd_blit_image(c, out, L::TRANSFER_SRC_OPTIMAL, self.images[i], L::TRANSFER_DST_OPTIMAL, &[blit], vk::Filter::NEAREST);
                    self.turn(c, self.images[i], L::TRANSFER_DST_OPTIMAL, L::PRESENT_SRC_KHR);
                }
                None => self.d.cmd_end_render_pass(c),
            }
        }
    }

    /// As the game does: a pass that draws depth and doesn't keep it.
    unsafe fn draw_depth(&self, c: vk::CommandBuffer) {
        let range = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::DEPTH, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };
        let layout = vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL;
        let tests = vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS | vk::PipelineStageFlags::LATE_FRAGMENT_TESTS;
        let b = vk::ImageMemoryBarrier::default().image(self.depth).new_layout(layout).dst_access_mask(vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE).subresource_range(range);
        let value = |depth| vk::ClearValue { depth_stencil: vk::ClearDepthStencilValue { depth, stencil: 0 } };
        let a = vk::RenderingAttachmentInfo::default()
            .image_view(self.depth_view)
            .image_layout(layout)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(vk::AttachmentStoreOp::DONT_CARE)
            .clear_value(value(0.0));
        let area = vk::Rect2D { offset: Default::default(), extent: vk::Extent2D { width: W, height: H } };
        unsafe {
            self.d.cmd_pipeline_barrier(c, vk::PipelineStageFlags::ALL_COMMANDS, tests, vk::DependencyFlags::empty(), &[], &[], &[b]);
            match self.pass {
                Some((pass, framebuffer)) => {
                    let clear = [value(0.0)];
                    let begin = vk::RenderPassBeginInfo::default().render_pass(pass).framebuffer(framebuffer).render_area(area).clear_values(&clear);
                    self.d.cmd_begin_render_pass(c, &begin, vk::SubpassContents::INLINE);
                }
                None => self.d.cmd_begin_rendering(c, &vk::RenderingInfo::default().render_area(area).layer_count(1).depth_attachment(&a)),
            }
            for y in 0..H {
                let row = vk::ClearRect {
                    rect: vk::Rect2D { offset: vk::Offset2D { x: 0, y: y as i32 }, extent: vk::Extent2D { width: W, height: 1 } },
                    base_array_layer: 0,
                    layer_count: 1,
                };
                let what = vk::ClearAttachment { aspect_mask: vk::ImageAspectFlags::DEPTH, color_attachment: 0, clear_value: value(scene(y)) };
                self.d.cmd_clear_attachments(c, &[what], &[row]);
            }
            match self.pass {
                Some(_) => self.d.cmd_end_render_pass(c),
                None => self.d.cmd_end_rendering(c),
            }
        }
    }

    unsafe fn show(&self, i: usize) {
        unsafe {
            self.run(&[self.drawn], |c| {
                self.draw_depth(c);
                self.draw_last(c, i);
            });
            let (chains, indices, waits) = ([self.chain], [i as u32], [self.drawn]);
            self.sc.queue_present(self.queue, &vk::PresentInfoKHR::default().swapchains(&chains).image_indices(&indices).wait_semaphores(&waits)).unwrap();
            self.d.queue_wait_idle(self.queue).unwrap();
        }
    }
}

fn set(file: &Path, json: &str) {
    // Only one check is about the menu.
    let mut v: serde_json::Value = serde_json::from_str(json).unwrap();
    if v.get("overlay").is_none() {
        v["overlay"] = false.into();
    }
    std::fs::write(file, v.to_string()).unwrap();
    // The layer looks at the file twice a second.
    std::thread::sleep(Duration::from_millis(600));
}

/// The menu in the game: drawn only while it's open, over everything.
unsafe fn menu(game: &Game, settings: &Path) {
    unsafe {
        let l = libloading::Library::new(library()).unwrap();
        let key: libloading::Symbol<extern "C" fn(u32, bool, u32) -> bool> = l.get(b"ruvai_fx_key").unwrap();
        let wheel: libloading::Symbol<extern "C" fn(f32, f32) -> bool> = l.get(b"ruvai_fx_wheel").unwrap();
        // Nothing else on: the menu has to show by itself. Wait for the hint
        // about its keys to be over first.
        set(settings, r#"{"overlay":true,"enabled":false,"hudFps":false,"hudClock":false}"#);
        game.frame();
        assert!(!key(0, true, 0));
        let from = std::time::Instant::now();
        while game.frame().at(40, 28) == LIGHT {
            assert!(from.elapsed() < Duration::from_secs(3), "the hint never came");
        }
        while game.frame().at(40, 28) != LIGHT {
            assert!(from.elapsed() < Duration::from_secs(12), "the hint never left");
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(key('e' as u32, true, 3) && key('e' as u32, false, 3) && wheel(0.0, 0.0));
        // So small a window shows one corner of it, with the chosen tab. Its
        // purple has to come out exact, on an sRGB picture too.
        let from = std::time::Instant::now();
        loop {
            let got = game.frame().at(26, 26);
            if got.iter().zip([255u8, 92, 139, 255]).all(|(a, b)| a.abs_diff(b) <= 3) {
                break;
            }
            assert!(from.elapsed() < Duration::from_secs(3), "no menu: {got:?}");
        }
        assert!(key(27, true, 0) && key(27, false, 0) && !wheel(0.0, 1.0));
        for _ in 0..4 {
            game.frame();
        }
        assert_eq!(game.frame().at(40, 28), LIGHT);
    }
}

/// ReShade presets: what each small effect in tests/fx should show.
unsafe fn presets(game: &Game, settings: &Path) {
    let dir = settings.parent().unwrap();
    let packs = dir.join("packs");
    std::fs::create_dir_all(packs.join("Shaders")).unwrap();
    std::fs::create_dir_all(packs.join("Textures")).unwrap();
    for f in ["Test.fx", "Broken.fx"] {
        std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fx").join(f), packs.join("Shaders").join(f)).unwrap();
    }
    image::RgbImage::from_raw(2, 2, vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]).unwrap().save(packs.join("Textures/card.png")).unwrap();
    let (preset, report) = (dir.join("preset.ini"), dir.join("reshade.json"));
    let json = |more: &str| format!(r#"{{"preset":{preset:?},"shaders":{packs:?}{more}}}"#);
    let load = |text: &str, more: &str| {
        let _ = std::fs::remove_file(&report);
        std::fs::write(&preset, text).unwrap();
        set(settings, &json(more));
        let from = std::time::Instant::now();
        while !report.exists() {
            unsafe { game.frame() };
            assert!(from.elapsed() < Duration::from_secs(20), "the preset never loaded: {text}");
            std::thread::sleep(Duration::from_millis(20));
        }
        for _ in 0..4 {
            unsafe { game.frame() };
        }
        unsafe { game.frame() }
    };
    let near = |s: &Shown, x: u32, y: u32, want: [f32; 3], what: &str| {
        let [b, g, r, _] = s.at(x, y);
        let off = [r, g, b].iter().zip(want).map(|(a, w)| (*a as f32 - w).abs()).fold(0.0, f32::max);
        assert!(off <= 2.5, "{what} at {x},{y}: {:?} should be {want:?}", [r, g, b]);
    };
    let rgb = |c: [u8; 4]| [c[2] as f32, c[1] as f32, c[0] as f32];
    let clean = |s: &Shown, what: &str| assert!(MENU[1].clone().all(|y| MENU[0].clone().all(|x| s.at(x, y) == MENU_IS)), "{what} got on the menu");
    let one = |t: &str| format!("Techniques={t}@Test.fx\n");

    let s = load(&one("Place"), "");
    for (x, y) in [(3, 2), (60, 2), (3, 29), (40, 20)] {
        let v = (y as f32 + 0.5) / H as f32 * 255.0;
        near(&s, x, y, [(x as f32 + 0.5) / W as f32 * 255.0, v, v], "place");
    }
    clean(&s, "place");
    let s = load(&one("Flip"), "");
    near(&s, 5, 25, rgb(LIGHT), "flip");
    near(&s, 50, 25, rgb(DARK), "flip");
    // Twice is back where it was, so passes do follow each other.
    let s = load("Techniques=Flip@Test.fx,Flip@Test.fx\n", "");
    near(&s, 5, 25, rgb(DARK), "flipped twice");
    let s = load("Techniques=Gone@Gone.fx,Broken@Broken.fx,Tinted@Test.fx\n[Test.fx]\nTint=0.5,1.0,0.0\n", "");
    let [r, g, _] = rgb(LIGHT);
    near(&s, 50, 25, [r / 2.0, g, 0.0], "tint, with two others broken");
    clean(&s, "tint");
    let said = std::fs::read_to_string(&report).unwrap();
    assert!(said.contains("Gone") && said.contains("Broken.fx") && said.contains("Tinted"), "{said}");
    // Only a value changes: nothing is loaded again.
    std::fs::remove_file(&report).unwrap();
    std::fs::write(&preset, "Techniques=Gone@Gone.fx,Broken@Broken.fx,Tinted@Test.fx\n[Test.fx]\nTint=1.0,0.25,1.0\n").unwrap();
    std::thread::sleep(Duration::from_millis(600));
    unsafe { game.frame() };
    let [r, g, b] = rgb(LIGHT);
    near(&unsafe { game.frame() }, 50, 25, [r, g / 4.0, b], "a changed value");
    assert!(!report.exists());
    // Ours first, then the preset.
    let s = load("Techniques=Tinted@Test.fx\n[Test.fx]\nTint=1.0,0.0,0.0\n", r#","saturation":0"#);
    near(&s, 50, 25, [0.2126 * r + 0.7152 * g + 0.0722 * b, 0.0, 0.0], "grey, then red");

    let s = load(&one("Average"), r#","cleanMenus":false"#);
    let share = (MENU[0].len() * MENU[1].len()) as f32 / (W * H) as f32;
    let (d, l) = (rgb(DARK), rgb(LIGHT));
    let pink = rgb(MENU_IS);
    near(&s, 9, 9, std::array::from_fn(|i| d[i] * (0.5 - share) + l[i] * 0.5 + pink[i] * share), "average");
    let s = load(&one("ShowDepth"), "");
    for y in [3, 25, 30] {
        near(&s, 50, y, [scene(y) * 4.0 * 255.0; 3], "depth");
    }
    let s = load(&one("RoundTrip"), "");
    near(&s, 5, 25, d, "to linear and back");
    near(&s, 50, 25, l, "to linear and back");
    let s = load(&one("Add"), "");
    near(&s, 5, 25, [d[0], d[1] + 51.0, d[2]], "added");
    let s = load(&one("Compute"), "");
    near(&s, 5, 3, [255.0, 255.0, 0.0], "compute");
    near(&s, 50, 25, [0.0; 3], "compute");
    let s = load(&one("ShowCard"), "");
    for (x, y, c) in [(5, 3, [255.0, 0.0, 0.0]), (50, 3, [0.0, 255.0, 0.0]), (5, 25, [0.0, 0.0, 255.0]), (50, 25, [255.0; 3])] {
        near(&s, x, y, c, "picture from a file");
    }
    let s = load(&one("History"), "");
    near(&s, 5, 25, [255.0, 255.0, 0.0], "kept from frame to frame");

    set(settings, "{}");
    near(&unsafe { game.frame() }, 50, 25, l, "no preset");
}

unsafe fn check(entry: &ash::Entry, i: &ash::Instance, physical: vk::PhysicalDevice, format: vk::Format, older: bool, settings: &Path) {
    unsafe {
        let _ = entry;
        let surfaces = ash::khr::surface::Instance::new(entry, i);
        let surface = ash::ext::headless_surface::Instance::new(entry, i).create_headless_surface(&Default::default(), None).unwrap();
        let family = i
            .get_physical_device_queue_family_properties(physical)
            .iter()
            .position(|f| f.queue_flags.contains(vk::QueueFlags::GRAPHICS))
            .unwrap() as u32;
        assert!(surfaces.get_physical_device_surface_support(physical, family, surface).unwrap());
        let caps = surfaces.get_physical_device_surface_capabilities(physical, surface).unwrap();

        let queues = [vk::DeviceQueueCreateInfo::default().queue_family_index(family).queue_priorities(&[1.0])];
        let extensions = [ash::khr::swapchain::NAME.as_ptr()];
        let d = i.create_device(physical, &vk::DeviceCreateInfo::default().push_next(&mut vk::PhysicalDeviceVulkan13Features::default().dynamic_rendering(true)).queue_create_infos(&queues).enabled_extension_names(&extensions), None).unwrap();
        let sc = ash::khr::swapchain::Device::new(i, &d);
        // As Rosemary asks for it: no more than copying into the pictures.
        // (Reading them back is this test's own.)
        let info = vk::SwapchainCreateInfoKHR::default()
            .surface(surface)
            .min_image_count(caps.min_image_count.max(2))
            .image_format(format)
            .image_color_space(vk::ColorSpaceKHR::SRGB_NONLINEAR)
            .image_extent(vk::Extent2D { width: W, height: H })
            .image_array_layers(1)
            .image_usage(match older {
                true => vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
                false => vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC,
            })
            .pre_transform(caps.current_transform)
            .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
            .present_mode(vk::PresentModeKHR::FIFO);
        let chain = sc.create_swapchain(&info, None).unwrap();

        let memory = i.get_physical_device_memory_properties(physical);
        let buffer = |usage| {
            let b = d.create_buffer(&vk::BufferCreateInfo::default().size((W * H * 4) as u64).usage(usage), None).unwrap();
            let needs = d.get_buffer_memory_requirements(b);
            let want = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
            let kind = (0..memory.memory_type_count)
                .find(|t| needs.memory_type_bits & (1 << t) != 0 && memory.memory_types[*t as usize].property_flags.contains(want))
                .unwrap();
            let m = d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(needs.size).memory_type_index(kind), None).unwrap();
            d.bind_buffer_memory(b, m, 0).unwrap();
            (b, m, d.map_memory(m, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()).unwrap().cast::<[u8; 4]>())
        };
        let (download, m2, seen) = buffer(vk::BufferUsageFlags::TRANSFER_DST);
        let extent = vk::Extent3D { width: W, height: H, depth: 1 };
        let depth = d
            .create_image(
                &vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(vk::Format::D32_SFLOAT)
                    .extent(extent)
                    .mip_levels(1)
                    .array_layers(1)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .usage(match older {
                        true => vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::TRANSIENT_ATTACHMENT,
                        false => vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
                    }),
                None,
            )
            .unwrap();
        let needs = d.get_image_memory_requirements(depth);
        let m3 = d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(needs.size).memory_type_index(needs.memory_type_bits.trailing_zeros()), None).unwrap();
        d.bind_image_memory(depth, m3, 0).unwrap();
        let range = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::DEPTH, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };
        let depth_view = d.create_image_view(&vk::ImageViewCreateInfo::default().image(depth).view_type(vk::ImageViewType::TYPE_2D).format(vk::Format::D32_SFLOAT).subresource_range(range), None).unwrap();
        let pass = older.then(|| {
            let layout = vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL;
            let a = [vk::AttachmentDescription::default()
                .format(vk::Format::D32_SFLOAT)
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::DONT_CARE)
                .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                .initial_layout(vk::ImageLayout::UNDEFINED)
                .final_layout(layout)];
            let r = vk::AttachmentReference::default().attachment(0).layout(layout);
            let s = [vk::SubpassDescription::default().depth_stencil_attachment(&r)];
            let pass = d.create_render_pass(&vk::RenderPassCreateInfo::default().attachments(&a).subpasses(&s), None).unwrap();
            let views = [depth_view];
            let f = vk::FramebufferCreateInfo::default().render_pass(pass).attachments(&views).width(W).height(H).layers(1);
            (pass, d.create_framebuffer(&f, None).unwrap())
        });
        let pool = d.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(family).flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER), None).unwrap();
        let images = sc.get_swapchain_images(chain).unwrap();
        let game = Game {
            last: last(i, physical, &d, format, older, &images),
            queue: d.get_device_queue(family, 0),
            images,
            c: d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1)).unwrap()[0],
            fence: d.create_fence(&Default::default(), None).unwrap(),
            drawn: d.create_semaphore(&Default::default(), None).unwrap(),
            download,
            seen,
            depth,
            depth_view,
            pass,
            chain,
            sc,
            d,
        };

        // Off, and on with nothing chosen: untouched.
        for off in [r#"{"enabled":false,"saturation":0}"#, "{}"] {
            set(settings, off);
            let s = game.frame();
            assert_eq!((s.at(5, 5), s.at(50, 20), s.at(22, 8)), (DARK, LIGHT, MENU_IS));
        }

        // Menus are found, and nothing of any effect gets on them or from
        // them onto the world beside them.
        let menu_is_clean = |s: &Shown, what: &str| {
            for y in MENU[1].clone() {
                for x in MENU[0].clone() {
                    assert_eq!(s.at(x, y), MENU_IS, "{what}: menu changed at {x},{y}");
                }
            }
        };
        set(settings, r#"{"saturation":0}"#);
        for _ in 0..6 {
            game.frame();
        }
        let s = game.frame();
        menu_is_clean(&s, "grey");
        let [b, g, r, _] = s.at(19, 8);
        assert!(b.abs_diff(g) < 3 && r.abs_diff(g) < 3, "the world beside the menu: {:?}", [b, g, r]);
        // The other way round, menus are part of the picture.
        set(settings, r#"{"saturation":0,"cleanMenus":false}"#);
        let [b, g, r, _] = game.frame().at(22, 8);
        assert!(b.abs_diff(g) < 3 && r.abs_diff(g) < 3, "the menu with the rest: {:?}", [b, g, r]);

        // No colour left, and the right brightness for each half.
        set(settings, r#"{"saturation":0}"#);
        let s = game.frame();
        for (at, was) in [((5, 5), DARK), ((50, 20), LIGHT)] {
            let [b, g, r, _] = s.at(at.0, at.1);
            let grey = 0.0722 * was[0] as f32 + 0.7152 * was[1] as f32 + 0.2126 * was[2] as f32;
            for c in [b, g, r] {
                assert!((c as f32 - grey).abs() <= 2.0, "{:?} should be grey {grey}", [b, g, r]);
            }
        }

        // Sharpening: more contrast at the edge, none added elsewhere.
        set(settings, r#"{"sharpen":1}"#);
        let s = game.frame();
        assert!(s.at(W / 2 - 1, 10)[1] < DARK[1] && s.at(W / 2, 10)[1] > LIGHT[1], "{:?} {:?}", s.at(W / 2 - 1, 10), s.at(W / 2, 10));
        for (x, was) in [(5, DARK), (50, LIGHT)] {
            assert!(s.at(x, 10).iter().zip(was).all(|(a, b)| a.abs_diff(b) <= 1), "{:?}", s.at(x, 10));
        }

        // Two and three passes, so both pictures between them get used; the
        // vignette darkens corners and leaves the middle.
        for json in [r#"{"fxaa":true,"vignette":1}"#, r#"{"fxaa":true,"sharpen":0.1,"vignette":1}"#] {
            set(settings, json);
            let s = game.frame();
            assert!(s.at(0, 0)[1] < DARK[1] / 2, "corner {:?}", s.at(0, 0));
            assert!(s.at(W / 2 + 4, H / 2)[1].abs_diff(LIGHT[1]) <= 2, "middle {:?}", s.at(W / 2 + 4, H / 2));
        }

        // Bright places glow into dark ones.
        set(settings, r#"{"bloom":1,"contrast":1.0}"#);
        game.frame();

        // Depth is found, and the right way up: the floor nears towards the
        // bottom, and the sky-side half is the wall.
        let settle = |json: &str| {
            set(settings, json);
            for _ in 0..4 {
                game.frame();
            }
            game.frame()
        };
        let s = settle(r#"{"showDepth":true}"#);
        for y in [3, 8, H - 6, H - 1] {
            let far = 0.5 / scene(y);
            let grey = 255.0 * (1.0 - (1.0 + far).log2() / 12.3);
            assert!((s.at(5, y)[1] as f32 - grey).abs() < 2.0, "row {y}: {:?} should be {grey}", s.at(5, y));
        }
        // The way surfaces face: the wall at the viewer, the floor up.
        let [b, g, r, _] = s.at(W - 8, 5);
        assert!(b < 40 && g.abs_diff(128) < 25 && r.abs_diff(128) < 25, "wall faces {:?}", [r, g, b]);
        let [_, g, _, _] = s.at(W - 8, H - 4);
        assert!(g < 60, "floor faces {:?}", s.at(W - 8, H - 4));

        // The corner where floor meets wall is shadowed, open wall isn't.
        let s = settle(r#"{"ao":1}"#);
        let row = |y: u32| s.at(50, y)[1];
        let corner = (H / 2..H).map(row).min().unwrap();
        assert!(corner + 8 < LIGHT[1], "no shadow in the corner: {:?}", (0..H).map(row).collect::<Vec<_>>());
        assert!(row(3) + 6 >= LIGHT[1], "shadow on open wall: {}", row(3));

        // The others run without upsetting anything.
        for json in [r#"{"reflect":1}"#, r#"{"dof":1}"#, r#"{"fxaa":true,"ao":0.6,"reflect":0.5,"dof":0.4,"bloom":0.3,"sharpen":0.3,"vignette":0.2}"#] {
            let s = settle(json);
            assert!(s.at(50, 5)[1] > 60 && s.at(5, 5)[1] < 120, "{json}: {:?} {:?}", s.at(50, 5), s.at(5, 5));
            menu_is_clean(&s, json);
            // Pink has no green: any of it here would have come off the menu.
            assert!(s.at(18, 8)[1] + 12 >= s.at(18, 3)[1], "{json}: the menu bled: {:?} {:?}", s.at(18, 8), s.at(18, 3));
        }

        presets(&game, settings);
        menu(&game, settings);

        // A picture on request.
        std::fs::write(settings.with_file_name("snapshot"), "").unwrap();
        settle(r#"{"ao":0.5}"#);
        std::thread::sleep(Duration::from_millis(200));
        let shot = std::fs::read(settings.with_file_name("snapshot.ppm")).expect("a snapshot");
        assert_eq!(shot.len(), format!("P6\n{W} {H}\n255\n").len() + (W * H * 3) as usize);
        std::fs::remove_file(settings.with_file_name("snapshot.ppm")).unwrap();

        game.d.device_wait_idle().unwrap();
        let l = &game.last;
        game.d.destroy_pipeline(l.pipeline, None);
        game.d.destroy_pipeline_layout(l.layout, None);
        game.d.destroy_shader_module(l.module, None);
        l.framebuffers.iter().for_each(|f| game.d.destroy_framebuffer(*f, None));
        game.d.destroy_render_pass(l.pass, None);
        l.views.iter().for_each(|v| game.d.destroy_image_view(*v, None));
        if let Some((image, memory, view)) = l.own {
            game.d.destroy_image_view(view, None);
            game.d.destroy_image(image, None);
            game.d.free_memory(memory, None);
        }
        if let Some(k) = &l.between {
            game.d.destroy_pipeline(k.pipeline, None);
            game.d.destroy_shader_module(k.module, None);
            game.d.destroy_pipeline_layout(k.layout, None);
            game.d.destroy_descriptor_pool(k.pool, None);
            game.d.destroy_descriptor_set_layout(k.set_layout, None);
            for (image, memory, view) in k.images {
                game.d.destroy_image_view(view, None);
                game.d.destroy_image(image, None);
                game.d.free_memory(memory, None);
            }
        }
        if let Some((pass, framebuffer)) = pass {
            game.d.destroy_framebuffer(framebuffer, None);
            game.d.destroy_render_pass(pass, None);
        }
        game.d.destroy_image_view(depth_view, None);
        game.d.destroy_image(depth, None);
        game.d.free_memory(m3, None);
        game.sc.destroy_swapchain(chain, None);
        game.d.destroy_semaphore(game.drawn, None);
        game.d.destroy_fence(game.fence, None);
        game.d.destroy_command_pool(pool, None);
        for (b, m) in [(download, m2)] {
            game.d.destroy_buffer(b, None);
            game.d.free_memory(m, None);
        }
        game.d.destroy_device(None);
        surfaces.destroy_surface(surface, None);
    }
}

#[test]
fn effects_reach_the_picture() {
    let dir = std::env::temp_dir().join(format!("ruvai-fx-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ruvai_fx.json"), ruvai_fx::manifest(&library())).unwrap();
    let settings = dir.join("settings.json");
    // The only test in this program, so nothing else reads these meanwhile.
    unsafe {
        std::env::set_var("VK_ADD_LAYER_PATH", &dir);
        std::env::set_var("VK_INSTANCE_LAYERS", ruvai_fx::LAYER_NAME);
        std::env::set_var("RUVAI_FX_CONFIG", &settings);
    }
    unsafe {
        let entry = ash::Entry::load().unwrap();
        let names = entry.enumerate_instance_layer_properties().unwrap();
        assert!(names.iter().any(|l| l.layer_name_as_c_str().is_ok_and(|n| n.to_str() == Ok(ruvai_fx::LAYER_NAME))), "the loader doesn't see the layer");
        let extensions = [ash::khr::surface::NAME.as_ptr(), ash::ext::headless_surface::NAME.as_ptr()];
        let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_3);
        let i = entry.create_instance(&vk::InstanceCreateInfo::default().application_info(&app).enabled_extension_names(&extensions), None).unwrap();
        let mut ran = 0;
        // One device by number, to run them side by side.
        let only: Option<usize> = std::env::var("RUVAI_FX_TEST_DEVICE").ok().and_then(|v| v.parse().ok());
        for (n, p) in i.enumerate_physical_devices().unwrap().into_iter().enumerate() {
            if only.is_some_and(|o| o != n) {
                continue;
            }
            let name = i.get_physical_device_properties(p).device_name_as_c_str().unwrap().to_string_lossy().into_owned();
            for (format, older) in [(vk::Format::B8G8R8A8_UNORM, false), (vk::Format::B8G8R8A8_SRGB, true)] {
                check(&entry, &i, p, format, older, &settings);
                println!("{name}: {format:?} passed, older passes: {older}");
                ran += 1;
            }
        }
        assert!(ran > 0, "no Vulkan device to test on");
        i.destroy_instance(None);
    }
    std::fs::remove_dir_all(dir).unwrap();
}
