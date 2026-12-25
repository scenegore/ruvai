//! Pictures of the menu's tabs over a picture, with a made-up Ruvai on the
//! other end: `menushot <picture> <output folder>`.

use ash::vk;
use ruvai_fx::{config::Config, effects::Target, overlay, paint::Painter};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::time::Duration;

const COLOR: vk::ImageSubresourceRange = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };
const LAYER: vk::ImageSubresourceLayers = vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 };

fn answer(ask: &str) -> Option<serde_json::Value> {
    use serde_json::json;
    let places = ["Frankfurt, Germany", "Paris, France", "London, United Kingdom"];
    Some(match ask {
        "servers" => (0..40).map(|n| json!({"id": format!("s{n}"), "playing": 12 - n % 5, "max": 12, "ping": 38 + n * 7, "fps": 59.8, "location": places.get(n as usize % 4)})).collect(),
        "friends" => json!([
            {"id": 1, "name": "A friend", "doing": "Murder Mystery 2", "joinable": true, "job": "s0"},
            {"id": 2, "name": "Someone with a very long display name", "doing": "Natural Disaster Survival and more words", "joinable": true, "job": "x"},
            {"id": 3, "name": "Third", "doing": "Online", "joinable": false}]),
        "chats" => json!([{"id": "c", "title": "A friend", "unread": 2, "preview": "want to trade?"}, {"id": "d", "title": "Group of four", "group": true, "preview": "see you there"}]),
        "messages" => json!([{"text": "hey", "from": "A friend"}, {"text": "want to trade? I have a few things you may like, and some of them are rather long to write about", "from": "A friend"}, {"text": "sure", "mine": true}]),
        _ => return None,
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [picture, out] = &args[..] else { panic!("menushot <picture> <output folder>") };
    std::fs::create_dir_all(out).unwrap();
    let socket = std::env::temp_dir().join(format!("menushot-{}.sock", std::process::id()));
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    // SAFETY: no other thread is there yet.
    unsafe { std::env::set_var("RUVAI_OVERLAY_SOCKET", &socket) };
    std::thread::spawn(move || {
        let (s, _) = listener.accept().unwrap();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
        let game = serde_json::json!({"re": "game", "ok": {"user": "player_one", "name": "Murder Mystery 2", "place": 142823291, "job": "s0", "location": "Frankfurt, Germany", "joined": now - 4_000_000}});
        writeln!(&s, "{game}").unwrap();
        writeln!(&s, "{}", serde_json::json!({"re": "notice", "ok": {"title": "A friend is playing", "body": "Murder Mystery 2"}})).unwrap();
        for line in BufReader::new(&s).lines() {
            let q: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
            let ask = q["ask"].as_str().unwrap();
            if let Some(a) = answer(ask) {
                let re = if ask == "messages" { "messages c" } else { ask };
                writeln!(&s, "{}", serde_json::json!({"re": re, "ok": a})).unwrap();
            }
        }
    });

    let img = image::open(picture).unwrap().to_rgba8();
    let extent = vk::Extent2D { width: img.width(), height: img.height() };
    let px = img.into_raw();
    unsafe {
        let entry = ash::Entry::load().unwrap();
        let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_3);
        let i = entry.create_instance(&vk::InstanceCreateInfo::default().application_info(&app), None).unwrap();
        let n: usize = std::env::var("RUVAI_FX_TEST_DEVICE").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        let physical = i.enumerate_physical_devices().unwrap()[n];
        let memory = i.get_physical_device_memory_properties(physical);
        let queues = [vk::DeviceQueueCreateInfo::default().queue_family_index(0).queue_priorities(&[1.0])];
        let d = i.create_device(physical, &vk::DeviceCreateInfo::default().queue_create_infos(&queues), None).unwrap();
        let queue = d.get_device_queue(0, 0);
        let pool = d.create_command_pool(&vk::CommandPoolCreateInfo::default().flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER), None).unwrap();
        let c = d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1)).unwrap()[0];
        let b = d.create_buffer(&vk::BufferCreateInfo::default().size(px.len() as u64).usage(vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST), None).unwrap();
        let needs = d.get_buffer_memory_requirements(b);
        let want = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let kind = (0..memory.memory_type_count).find(|k| needs.memory_type_bits >> k & 1 == 1 && memory.memory_types[*k as usize].property_flags.contains(want)).unwrap();
        let m = d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(needs.size).memory_type_index(kind), None).unwrap();
        d.bind_buffer_memory(b, m, 0).unwrap();
        let mapped: *mut u8 = d.map_memory(m, 0, vk::WHOLE_SIZE, Default::default()).unwrap().cast();

        let target = Target { format: vk::Format::R8G8B8A8_UNORM, extent, srgb: false };
        let usage = vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::COLOR_ATTACHMENT;
        let to = d.create_image(&vk::ImageCreateInfo::default().image_type(vk::ImageType::TYPE_2D).format(target.format).extent(extent.into()).mip_levels(1).array_layers(1).samples(vk::SampleCountFlags::TYPE_1).usage(usage), None).unwrap();
        ruvai_fx::effects::back(&d, &memory, to).unwrap();
        let view = d.create_image_view(&vk::ImageViewCreateInfo::default().image(to).view_type(vk::ImageViewType::TYPE_2D).format(target.format).subresource_range(COLOR), None).unwrap();
        let mut painter = Painter::new(&d, &memory, target, 1).unwrap();
        let framebuffer = d.create_framebuffer(&vk::FramebufferCreateInfo::default().render_pass(painter.render_pass).attachments(&[view]).width(extent.width).height(extent.height).layers(1), None).unwrap();

        let mut menu = overlay::Menu::default();
        let mut config = Config { hud_played: true, hud_server: true, ..Default::default() };
        overlay::ruvai_fx_motion(700.0, 300.0, 0.0, 0.0, extent.width as f32, extent.height as f32, false);
        // The last is a chat, opened and written in.
        for tab in 0..7 {
            overlay::open_at(if tab == 6 { 3 } else { tab });
            for step in 0..12 {
                if tab == 6 {
                    let at = |x, y| overlay::ruvai_fx_motion(x, y, 0.0, 0.0, extent.width as f32, extent.height as f32, false);
                    match step {
                        2 => _ = at(516.0, 99.0),
                        6 => _ = at(200.0, 566.0),
                        3 | 7 => _ = overlay::ruvai_fx_button(1, true),
                        4 | 8 => _ = overlay::ruvai_fx_button(1, false),
                        10 => {
                            for (n, c) in "Hello!".chars().enumerate() {
                                let key = 0x10000 + n as u32;
                                println!("kept {}, typed {}", overlay::ruvai_fx_key(key, true, 0), overlay::ruvai_fx_text(c as u32));
                                overlay::ruvai_fx_key(key, false, 0);
                            }
                        }
                        _ => {}
                    }
                }
                menu.wanted(&config);
                std::ptr::copy_nonoverlapping(px.as_ptr(), mapped, px.len());
                let drawing = menu.run(extent, &mut config, None, false, 0);
                let copy = [vk::BufferImageCopy::default().image_subresource(LAYER).image_extent(extent.into())];
                let any = vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE;
                let all = vk::PipelineStageFlags::ALL_COMMANDS;
                let turn = |a, z| d.cmd_pipeline_barrier(c, all, all, vk::DependencyFlags::empty(), &[], &[], &[vk::ImageMemoryBarrier::default().image(to).old_layout(a).new_layout(z).src_access_mask(any).dst_access_mask(any).subresource_range(COLOR)]);
                use vk::ImageLayout as L;
                d.begin_command_buffer(c, &vk::CommandBufferBeginInfo::default()).unwrap();
                turn(L::UNDEFINED, L::TRANSFER_DST_OPTIMAL);
                d.cmd_copy_buffer_to_image(c, b, to, L::TRANSFER_DST_OPTIMAL, &copy);
                turn(L::TRANSFER_DST_OPTIMAL, L::COLOR_ATTACHMENT_OPTIMAL);
                painter.record(&d, c, 0, framebuffer, drawing).unwrap();
                turn(L::COLOR_ATTACHMENT_OPTIMAL, L::TRANSFER_SRC_OPTIMAL);
                d.cmd_copy_image_to_buffer(c, to, L::TRANSFER_SRC_OPTIMAL, b, &copy);
                d.end_command_buffer(c).unwrap();
                d.queue_submit(queue, &[vk::SubmitInfo::default().command_buffers(&[c])], vk::Fence::null()).unwrap();
                d.queue_wait_idle(queue).unwrap();
                std::thread::sleep(Duration::from_millis(60));
            }
            let seen = std::slice::from_raw_parts(mapped, px.len()).to_vec();
            let all = image::DynamicImage::from(image::RgbaImage::from_raw(extent.width, extent.height, seen).unwrap()).to_rgb8();
            all.save(PathBuf::from(out).join(format!("tab{tab}.png"))).unwrap();
        }
    }
    let _ = std::fs::remove_file(socket);
}
