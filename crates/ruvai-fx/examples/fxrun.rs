//! Draw effects on a picture without a game, to look at what they do.
//!
//!     fxrun <shader folder> <picture> <output folder> [n/of | preset.ini]
//!
//! Every technique of every file is drawn by itself for a few frames. `ONLY=name` picks files by name, `FRAMES=n` draws longer. Prints
//! what doesn't run, and what comes out unchanged or in one flat colour.

use ash::vk;
use ruvai_fx::reshade::{self, preset::*, run::*};
use std::path::PathBuf;

const COLOR: vk::ImageSubresourceRange = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };
const LAYER: vk::ImageSubresourceLayers = vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 };

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, picture, out, rest @ ..] = &args[..] else { panic!("fxrun <shaders> <picture> <output> [n/of]") };
    let ini = rest.first().filter(|r| r.ends_with(".ini"));
    let only = std::env::var("ONLY").unwrap_or_default();
    let frames: u32 = std::env::var("FRAMES").ok().and_then(|f| f.parse().ok()).unwrap_or(6);
    let (part, of) = rest.first().filter(|_| ini.is_none()).and_then(|p| p.split_once('/')).map_or((0, 1), |(a, b)| (a.parse::<usize>().unwrap(), b.parse().unwrap()));
    let img = image::open(picture).unwrap().to_rgba8();
    let extent = vk::Extent2D { width: img.width(), height: img.height() };
    let px = img.into_raw();
    std::fs::create_dir_all(out).unwrap();
    unsafe {
        let entry = ash::Entry::load().unwrap();
        let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_3);
        let i = entry.create_instance(&vk::InstanceCreateInfo::default().application_info(&app), None).unwrap();
        let n: usize = std::env::var("RUVAI_FX_TEST_DEVICE").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        let physical = i.enumerate_physical_devices().unwrap()[n];
        let p = i.get_physical_device_properties(physical);
        let memory = i.get_physical_device_memory_properties(physical);
        let queues = [vk::DeviceQueueCreateInfo::default().queue_family_index(0).queue_priorities(&[1.0])];
        let d = i.create_device(physical, &vk::DeviceCreateInfo::default().queue_create_infos(&queues), None).unwrap();
        let queue = d.get_device_queue(0, 0);
        let pool = d.create_command_pool(&vk::CommandPoolCreateInfo::default().flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER), None).unwrap();
        let c = d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1)).unwrap()[0];
        let bytes = px.len() as u64;
        let b = d.create_buffer(&vk::BufferCreateInfo::default().size(bytes * 2).usage(vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST), None).unwrap();
        let needs = d.get_buffer_memory_requirements(b);
        let want = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT | vk::MemoryPropertyFlags::HOST_CACHED;
        let kind = (0..memory.memory_type_count).find(|k| needs.memory_type_bits >> k & 1 == 1 && memory.memory_types[*k as usize].property_flags.contains(want)).unwrap();
        let m = d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(needs.size).memory_type_index(kind), None).unwrap();
        d.bind_buffer_memory(b, m, 0).unwrap();
        let mapped: *mut u8 = d.map_memory(m, 0, vk::WHOLE_SIZE, Default::default()).unwrap().cast();
        std::ptr::copy_nonoverlapping(px.as_ptr(), mapped, px.len());
        // A floor under a wall, as Roblox writes depth.
        let depth: Vec<u8> = (0..extent.height)
            .flat_map(|y| {
                let up = (y as f32 + 0.5) / extent.height as f32 * 2.0 - 1.0;
                let far = (4.0 / (up * 0.7).max(0.0001)).min(120.0);
                (0..extent.width).flat_map(move |x| (0.5 / if x / 200 % 3 == 1 { far.min(25.0) } else { far }).to_ne_bytes())
            })
            .collect();
        std::ptr::copy_nonoverlapping(depth.as_ptr(), mapped.add(px.len()), depth.len());
        let image = |format| {
            let u = vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED;
            let info = vk::ImageCreateInfo::default().image_type(vk::ImageType::TYPE_2D).format(format).extent(extent.into()).mip_levels(1).array_layers(1).samples(vk::SampleCountFlags::TYPE_1).usage(u);
            let i = d.create_image(&info, None).unwrap();
            ruvai_fx::effects::back(&d, &memory, i).unwrap();
            i
        };
        let format = vk::Format::R8G8B8A8_UNORM;
        let (from, to, deep) = (image(format), image(format), image(vk::Format::R32_SFLOAT));
        let view = d.create_image_view(&vk::ImageViewCreateInfo::default().image(deep).view_type(vk::ImageViewType::TYPE_2D).format(vk::Format::R32_SFLOAT).subresource_range(COLOR), None).unwrap();
        let scene = ruvai_fx::effects::Scene { view, area: extent, reversed: true };
        use vk::ImageLayout as L;
        let turn = |image, a, z| {
            let any = vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE;
            let all = vk::PipelineStageFlags::ALL_COMMANDS;
            d.cmd_pipeline_barrier(c, all, all, vk::DependencyFlags::empty(), &[], &[], &[vk::ImageMemoryBarrier::default().image(image).old_layout(a).new_layout(z).src_access_mask(any).dst_access_mask(any).subresource_range(COLOR)]);
        };
        let go = |f: &mut dyn FnMut()| {
            d.begin_command_buffer(c, &vk::CommandBufferBeginInfo::default()).unwrap();
            f();
            d.end_command_buffer(c).unwrap();
            d.queue_submit(queue, &[vk::SubmitInfo::default().command_buffers(&[c])], vk::Fence::null()).unwrap();
            d.queue_wait_idle(queue).unwrap();
        };
        let part_of = |offset| [vk::BufferImageCopy::default().buffer_offset(offset).image_subresource(LAYER).image_extent(extent.into())];
        go(&mut || {
            for (i, at, end) in [(from, 0, L::TRANSFER_SRC_OPTIMAL), (deep, bytes, L::SHADER_READ_ONLY_OPTIMAL)] {
                turn(i, L::UNDEFINED, L::TRANSFER_DST_OPTIMAL);
                d.cmd_copy_buffer_to_image(c, b, i, L::TRANSFER_DST_OPTIMAL, &part_of(at));
                turn(i, L::TRANSFER_DST_OPTIMAL, end);
            }
        });

        let (mut good, mut bad) = (0, 0);
        let mut files = Library::new(folder.as_ref()).effects;
        if let Some(p) = ini {
            files = vec![PathBuf::from(p)];
        }
        for file in files.iter().enumerate().filter(|(n, _)| n % of == part).map(|(_, f)| f) {
            let name = file.file_name().unwrap().to_string_lossy().into_owned();
            if !name.contains(&only) {
                continue;
            }
            // Includes come from the pack the file is in.
            let root = if ini.is_some() { folder.as_ref() } else { file.ancestors().take_while(|a| *a != PathBuf::from(folder)).last().unwrap() };
            let setting = reshade::Setting { width: extent.width, height: extent.height, reversed: true, vendor: p.vendor_id, device: p.device_id, defines: vec![], include: Library::new(root).include };
            let techs: Vec<String> = if ini.is_some() { vec!["preset".into()] } else { match reshade::compile(file, &setting, None) {
                Ok(e) => e.techniques.into_iter().map(|t| t.name).collect(),
                Err(e) => {
                    println!("FAIL {name}: {e}");
                    bad += 1;
                    continue;
                }
            } };
            for t in techs {
                let preset = match ini {
                    Some(p) => Preset::parse(&std::fs::read_to_string(p).unwrap()),
                    None => Preset { techniques: vec![(t.clone(), Some(name.clone()))], ..Default::default() },
                };
                let made = Chain::new(Order {
                    d: d.clone(),
                    memory,
                    extent,
                    format,
                    frames: 1,
                    vendor: p.vendor_id,
                    device: p.device_id,
                    folder: root.into(),
                    name: t.clone(),
                    preset,
                    stop: Default::default(),
                });
                let mut chain = match made {
                    Ok(c) if c.report.failed.is_empty() => c,
                    r => {
                        bad += 1;
                        println!("FAIL {name} {t}: {}", r.map_or_else(|e| e, |c| format!("{:?}", c.report.failed)));
                        continue;
                    }
                };
                let mut took = std::time::Duration::ZERO;
                for _ in 0..frames {
                    let at = std::time::Instant::now();
                    go(&mut || {
                        turn(to, L::UNDEFINED, L::TRANSFER_DST_OPTIMAL);
                        chain.record(c, 0, from, to, Some(&scene), 0.0);
                        turn(to, L::TRANSFER_DST_OPTIMAL, L::TRANSFER_SRC_OPTIMAL);
                    });
                    took = at.elapsed();
                }
                go(&mut || d.cmd_copy_image_to_buffer(c, to, L::TRANSFER_SRC_OPTIMAL, b, &part_of(0)));
                let seen = std::slice::from_raw_parts(mapped, px.len());
                let changed = seen.chunks_exact(4).zip(px.chunks_exact(4)).filter(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 1)).count() * 400 / px.len();
                let flat = seen.chunks_exact(4).all(|p| p[..3] == seen[..3]);
                println!("{} {name} {t}: {changed}% changed, {:.1} ms", if flat { "FLAT" } else if changed == 0 { "SAME" } else { "ok" }, took.as_secs_f64() * 1000.0);
                good += 1;
                let small = image::RgbaImage::from_raw(extent.width, extent.height, seen.to_vec()).unwrap();
                let small = image::DynamicImage::from(small).thumbnail(480, 270).to_rgb8();
                small.save(PathBuf::from(out).join(format!("{name}-{t}.png"))).unwrap();
            }
        }
        println!("{good} ran, {bad} failed");
    }
}
