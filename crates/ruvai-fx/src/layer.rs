//! The loader's side: joining the chain of layers and catching the few calls
//! that matter.

use crate::config::Watched;
use crate::depth::{self, Depth, ImageInfo, PassInfo};
use crate::effects::{Effects, Scene, Target};
use crate::reshade::keep::Keeper;
use crate::hud::{ColourInfo, Hud, Resume, WAITING};
use ash::vk::{self, Handle};
use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

// ── The loader's structures (vk_layer.h) ────────────────────────────────────

#[repr(C)]
pub struct NegotiateInterface {
    s_type: i32,
    next: *mut c_void,
    version: u32,
    get_instance_proc_addr: Option<vk::PFN_vkGetInstanceProcAddr>,
    get_device_proc_addr: Option<vk::PFN_vkGetDeviceProcAddr>,
    get_physical_device_proc_addr: Option<vk::PFN_vkGetInstanceProcAddr>,
}

const INSTANCE_LINK: i32 = 47;
const DEVICE_LINK: i32 = 48;

/// `VkLayerInstanceCreateInfo` and `VkLayerDeviceCreateInfo`: the same shape.
#[repr(C)]
struct ChainInfo<L> {
    s_type: i32,
    next: *const c_void,
    /// 0: `link` is the next layer.
    function: i32,
    link: *mut L,
}

#[repr(C)]
struct InstanceLink {
    next: *mut InstanceLink,
    get_instance_proc_addr: vk::PFN_vkGetInstanceProcAddr,
    get_physical_device_proc_addr: Option<vk::PFN_vkGetInstanceProcAddr>,
}

#[repr(C)]
struct DeviceLink {
    next: *mut DeviceLink,
    get_instance_proc_addr: vk::PFN_vkGetInstanceProcAddr,
    get_device_proc_addr: vk::PFN_vkGetDeviceProcAddr,
}

/// Find our link in a create call and move it on for the layer after us.
unsafe fn take_link<L: Copy>(mut next: *const c_void, s_type: i32, after: impl Fn(&L) -> *mut L) -> Option<L> {
    while !next.is_null() {
        let info = next as *mut ChainInfo<L>;
        unsafe {
            if (*info).s_type == s_type && (*info).function == 0 && !(*info).link.is_null() {
                let link = *(*info).link;
                (*info).link = after(&link);
                return Some(link);
            }
            next = (*info).next;
        }
    }
    None
}

impl Clone for InstanceLink {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for InstanceLink {}
impl Clone for DeviceLink {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for DeviceLink {}

// ── What we keep ────────────────────────────────────────────────────────────

struct InstanceData {
    api: ash::Instance,
    next: vk::PFN_vkGetInstanceProcAddr,
    capabilities: Option<vk::PFN_vkGetPhysicalDeviceSurfaceCapabilitiesKHR>,
}

struct Swapchain {
    target: Target,
    images: Vec<vk::Image>,
    /// Made on the first present; None after a failure too, with `failed` set.
    effects: Option<Effects>,
    failed: bool,
    /// The ReShade preset. Goes after the effects, which wait for the card.
    keeper: Keeper,
    menu: crate::overlay::Menu,
}

struct DeviceData {
    api: ash::Device,
    next: vk::PFN_vkGetDeviceProcAddr,
    swapchain: ash::khr::swapchain::DeviceFn,
    /// None if the device was made without the swapchain extension.
    has_swapchain: bool,
    instance: Arc<InstanceData>,
    physical: vk::PhysicalDevice,
    memory: vk::PhysicalDeviceMemoryProperties,
    families: Vec<vk::QueueFamilyProperties>,
    state: Mutex<DeviceState>,
    /// Apart from `state`: the game's drawing threads come by here.
    depth: Mutex<Depth>,
    hud: Mutex<Hud>,
    begin_rendering: Option<vk::PFN_vkCmdBeginRendering>,
    end_rendering: Option<vk::PFN_vkCmdEndRendering>,
    create_render_pass2: Option<vk::PFN_vkCreateRenderPass2>,
    begin_render_pass2: Option<vk::PFN_vkCmdBeginRenderPass2>,
    end_render_pass2: Option<vk::PFN_vkCmdEndRenderPass2>,
    trace: Option<Mutex<Trace>>,
}

/// With `RUVAI_FX_TRACE=1`: what passes a frame is made of, for one frame
/// every few hundred, a few times.
#[derive(Default)]
struct Trace {
    frame: u32,
    lines: Vec<String>,
}

impl DeviceData {
    fn note(&self, line: impl FnOnce() -> String) {
        if let Some(t) = &self.trace {
            let mut t = lock(t);
            if t.frame % 600 == 599 && t.frame < 6000 && t.lines.len() < 120 {
                let l = line();
                t.lines.push(l);
            }
        }
    }
}

struct DeviceState {
    queues: HashMap<vk::Queue, u32>,
    swapchains: HashMap<vk::SwapchainKHR, Swapchain>,
    config: Watched,
}

static INSTANCES: LazyLock<Mutex<HashMap<usize, Arc<InstanceData>>>> = LazyLock::new(Default::default);
static DEVICES: LazyLock<Mutex<HashMap<usize, Arc<DeviceData>>>> = LazyLock::new(Default::default);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Every handle made from the same instance or device starts with the same
/// pointer to the loader's table.
fn key(handle: u64) -> usize {
    unsafe { *(handle as *const usize) }
}

fn device_of(handle: u64) -> Option<Arc<DeviceData>> {
    lock(&DEVICES).get(&key(handle)).cloned()
}

fn instance_of(handle: u64) -> Option<Arc<InstanceData>> {
    lock(&INSTANCES).get(&key(handle)).cloned()
}

pub fn say(text: impl std::fmt::Display) {
    eprintln!("ruvai-fx: {text}");
}

// ── Entry points ────────────────────────────────────────────────────────────

/// # Safety
/// Called by the Vulkan loader with its own structure.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vkNegotiateLoaderLayerInterfaceVersion(interface: *mut NegotiateInterface) -> vk::Result {
    let Some(i) = (unsafe { interface.as_mut() }) else { return vk::Result::ERROR_INITIALIZATION_FAILED };
    if i.version < 2 {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    }
    i.version = 2;
    i.get_instance_proc_addr = Some(get_instance_proc_addr);
    i.get_device_proc_addr = Some(get_device_proc_addr);
    i.get_physical_device_proc_addr = None;
    vk::Result::SUCCESS
}

macro_rules! entry {
    ($f:expr, $t:ty) => {
        Some(unsafe { std::mem::transmute::<$t, unsafe extern "system" fn()>($f) })
    };
}

fn ours_device(name: &[u8]) -> vk::PFN_vkVoidFunction {
    match name {
        b"vkGetDeviceProcAddr" => entry!(get_device_proc_addr, vk::PFN_vkGetDeviceProcAddr),
        b"vkDestroyDevice" => entry!(destroy_device, vk::PFN_vkDestroyDevice),
        b"vkGetDeviceQueue" => entry!(get_device_queue, vk::PFN_vkGetDeviceQueue),
        b"vkGetDeviceQueue2" => entry!(get_device_queue2, vk::PFN_vkGetDeviceQueue2),
        b"vkCreateImage" => entry!(create_image, vk::PFN_vkCreateImage),
        b"vkDestroyImage" => entry!(destroy_image, vk::PFN_vkDestroyImage),
        b"vkCreateImageView" => entry!(create_image_view, vk::PFN_vkCreateImageView),
        b"vkDestroyImageView" => entry!(destroy_image_view, vk::PFN_vkDestroyImageView),
        b"vkCreateRenderPass" => entry!(create_render_pass, vk::PFN_vkCreateRenderPass),
        b"vkDestroyRenderPass" => entry!(destroy_render_pass, vk::PFN_vkDestroyRenderPass),
        b"vkCreateFramebuffer" => entry!(create_framebuffer, vk::PFN_vkCreateFramebuffer),
        b"vkDestroyFramebuffer" => entry!(destroy_framebuffer, vk::PFN_vkDestroyFramebuffer),
        b"vkCmdBeginRenderPass" => entry!(begin_render_pass, vk::PFN_vkCmdBeginRenderPass),
        b"vkCmdBlitImage" => entry!(blit_image, vk::PFN_vkCmdBlitImage),
        b"vkCmdCopyImage" => entry!(copy_image, vk::PFN_vkCmdCopyImage),
        b"vkUpdateDescriptorSets" => entry!(update_descriptor_sets, vk::PFN_vkUpdateDescriptorSets),
        b"vkCmdDraw" => entry!(draw_plain, vk::PFN_vkCmdDraw),
        b"vkCmdDrawIndexed" => entry!(draw_indexed, vk::PFN_vkCmdDrawIndexed),
        b"vkCmdDrawIndirect" => entry!(draw_indirect, vk::PFN_vkCmdDrawIndirect),
        b"vkCmdDrawIndexedIndirect" => entry!(draw_indexed_indirect, vk::PFN_vkCmdDrawIndexedIndirect),
        b"vkCmdEndRenderPass" => entry!(end_render_pass, vk::PFN_vkCmdEndRenderPass),
        _ => None,
    }
}

fn ours_swapchain(name: &[u8]) -> vk::PFN_vkVoidFunction {
    match name {
        b"vkCreateSwapchainKHR" => entry!(create_swapchain, vk::PFN_vkCreateSwapchainKHR),
        b"vkDestroySwapchainKHR" => entry!(destroy_swapchain, vk::PFN_vkDestroySwapchainKHR),
        b"vkQueuePresentKHR" => entry!(queue_present, vk::PFN_vkQueuePresentKHR),
        _ => None,
    }
}

fn ours_rendering(name: &[u8]) -> vk::PFN_vkVoidFunction {
    match name {
        b"vkCmdBeginRendering" | b"vkCmdBeginRenderingKHR" => entry!(begin_rendering, vk::PFN_vkCmdBeginRendering),
        b"vkCmdEndRendering" | b"vkCmdEndRenderingKHR" => entry!(end_rendering, vk::PFN_vkCmdEndRendering),
        _ => None,
    }
}

fn ours_render_pass2(name: &[u8]) -> vk::PFN_vkVoidFunction {
    match name {
        b"vkCreateRenderPass2" | b"vkCreateRenderPass2KHR" => entry!(create_render_pass2, vk::PFN_vkCreateRenderPass2),
        b"vkCmdBeginRenderPass2" | b"vkCmdBeginRenderPass2KHR" => entry!(begin_render_pass2, vk::PFN_vkCmdBeginRenderPass2),
        b"vkCmdEndRenderPass2" | b"vkCmdEndRenderPass2KHR" => entry!(end_render_pass2, vk::PFN_vkCmdEndRenderPass2),
        _ => None,
    }
}

unsafe extern "system" fn get_instance_proc_addr(instance: vk::Instance, name: *const c_char) -> vk::PFN_vkVoidFunction {
    let n = unsafe { CStr::from_ptr(name) }.to_bytes();
    let ours = match n {
        b"vkGetInstanceProcAddr" => entry!(get_instance_proc_addr, vk::PFN_vkGetInstanceProcAddr),
        b"vkCreateInstance" => entry!(create_instance, vk::PFN_vkCreateInstance),
        b"vkDestroyInstance" => entry!(destroy_instance, vk::PFN_vkDestroyInstance),
        b"vkCreateDevice" => entry!(create_device, vk::PFN_vkCreateDevice),
        _ => ours_device(n).or_else(|| ours_swapchain(n)),
    };
    if ours.is_some() || instance.is_null() {
        return ours;
    }
    let i = instance_of(instance.as_raw())?;
    unsafe { (i.next)(instance, name) }
}

unsafe extern "system" fn get_device_proc_addr(device: vk::Device, name: *const c_char) -> vk::PFN_vkVoidFunction {
    let n = unsafe { CStr::from_ptr(name) }.to_bytes();
    let d = device_of(device.as_raw())?;
    ours_device(n)
        .or_else(|| if d.has_swapchain { ours_swapchain(n) } else { None })
        .or_else(|| if d.has_swapchain && d.begin_rendering.is_some() && d.end_rendering.is_some() { ours_rendering(n) } else { None })
        .or_else(|| if d.create_render_pass2.is_some() && d.begin_render_pass2.is_some() && d.end_render_pass2.is_some() { ours_render_pass2(n) } else { None })
        .or_else(|| unsafe { (d.next)(device, name) })
}

unsafe extern "system" fn create_instance(info: *const vk::InstanceCreateInfo<'_>, alloc: *const vk::AllocationCallbacks<'_>, out: *mut vk::Instance) -> vk::Result {
    unsafe {
        let Some(link) = take_link::<InstanceLink>((*info).p_next, INSTANCE_LINK, |l| l.next) else {
            return vk::Result::ERROR_INITIALIZATION_FAILED;
        };
        let next = link.get_instance_proc_addr;
        let Some(create) = next(vk::Instance::null(), c"vkCreateInstance".as_ptr()) else {
            return vk::Result::ERROR_INITIALIZATION_FAILED;
        };
        let create: vk::PFN_vkCreateInstance = std::mem::transmute(create);
        let r = create(info, alloc, out);
        if r != vk::Result::SUCCESS {
            return r;
        }
        let handle = *out;
        let get = |n: &CStr| next(handle, n.as_ptr()).map_or(std::ptr::null(), |f| f as *const c_void);
        let data = InstanceData {
            api: ash::Instance::load_with(get, handle),
            next,
            capabilities: next(handle, c"vkGetPhysicalDeviceSurfaceCapabilitiesKHR".as_ptr()).map(|f| std::mem::transmute(f)),
        };
        lock(&INSTANCES).insert(key(handle.as_raw()), Arc::new(data));
        r
    }
}

unsafe extern "system" fn destroy_instance(instance: vk::Instance, alloc: *const vk::AllocationCallbacks<'_>) {
    if instance.is_null() {
        return;
    }
    if let Some(i) = lock(&INSTANCES).remove(&key(instance.as_raw())) {
        unsafe { (i.api.fp_v1_0().destroy_instance)(instance, alloc) }
    }
}

unsafe extern "system" fn create_device(physical: vk::PhysicalDevice, info: *const vk::DeviceCreateInfo<'_>, alloc: *const vk::AllocationCallbacks<'_>, out: *mut vk::Device) -> vk::Result {
    unsafe {
        let Some(instance) = instance_of(physical.as_raw()) else { return vk::Result::ERROR_INITIALIZATION_FAILED };
        let Some(link) = take_link::<DeviceLink>((*info).p_next, DEVICE_LINK, |l| l.next) else {
            return vk::Result::ERROR_INITIALIZATION_FAILED;
        };
        let Some(create) = (link.get_instance_proc_addr)(instance.api.handle(), c"vkCreateDevice".as_ptr()) else {
            return vk::Result::ERROR_INITIALIZATION_FAILED;
        };
        let create: vk::PFN_vkCreateDevice = std::mem::transmute(create);
        let r = create(physical, info, alloc, out);
        if r != vk::Result::SUCCESS {
            return r;
        }
        let handle = *out;
        let next = link.get_device_proc_addr;
        let get = |n: &CStr| next(handle, n.as_ptr()).map_or(std::ptr::null(), |f| f as *const c_void);
        let extensions = match (*info).enabled_extension_count {
            0 => &[][..],
            n => std::slice::from_raw_parts((*info).pp_enabled_extension_names, n as usize),
        };
        let data = DeviceData {
            api: ash::Device::load_with(get, handle),
            next,
            swapchain: ash::khr::swapchain::DeviceFn::load(get),
            has_swapchain: extensions.iter().any(|e| CStr::from_ptr(*e) == ash::khr::swapchain::NAME),
            memory: instance.api.get_physical_device_memory_properties(physical),
            families: instance.api.get_physical_device_queue_family_properties(physical),
            begin_rendering: next(handle, c"vkCmdBeginRendering".as_ptr())
                .or_else(|| next(handle, c"vkCmdBeginRenderingKHR".as_ptr()))
                .map(|f| std::mem::transmute(f)),
            end_rendering: next(handle, c"vkCmdEndRendering".as_ptr())
                .or_else(|| next(handle, c"vkCmdEndRenderingKHR".as_ptr()))
                .map(|f| std::mem::transmute(f)),
            create_render_pass2: next(handle, c"vkCreateRenderPass2".as_ptr())
                .or_else(|| next(handle, c"vkCreateRenderPass2KHR".as_ptr()))
                .map(|f| std::mem::transmute(f)),
            begin_render_pass2: next(handle, c"vkCmdBeginRenderPass2".as_ptr())
                .or_else(|| next(handle, c"vkCmdBeginRenderPass2KHR".as_ptr()))
                .map(|f| std::mem::transmute(f)),
            end_render_pass2: next(handle, c"vkCmdEndRenderPass2".as_ptr())
                .or_else(|| next(handle, c"vkCmdEndRenderPass2KHR".as_ptr()))
                .map(|f| std::mem::transmute(f)),
            depth: Mutex::default(),
            hud: Mutex::default(),
            trace: std::env::var_os("RUVAI_FX_TRACE").map(|_| Mutex::default()),
            instance,
            physical,
            state: Mutex::new(DeviceState {
                queues: HashMap::new(),
                swapchains: HashMap::new(),
                config: Watched::new(std::env::var_os("RUVAI_FX_CONFIG").map(Into::into)),
            }),
        };
        lock(&DEVICES).insert(key(handle.as_raw()), Arc::new(data));
        r
    }
}

unsafe extern "system" fn destroy_device(device: vk::Device, alloc: *const vk::AllocationCallbacks<'_>) {
    if device.is_null() {
        return;
    }
    let Some(d) = lock(&DEVICES).remove(&key(device.as_raw())) else { return };
    DEVICES_GONE.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    // Swapchains should be gone by now; games that quit in a hurry leave them.
    for (_, mut s) in lock(&d.state).swapchains.drain() {
        if let Some(e) = s.effects.take() {
            unsafe { e.destroy(&d.api) }
        }
    }
    unsafe {
        lock(&d.depth).destroy(&d.api);
        lock(&d.hud).destroy(&d.api);
        (d.api.fp_v1_0().destroy_device)(device, alloc)
    }
}

unsafe extern "system" fn get_device_queue(device: vk::Device, family: u32, index: u32, out: *mut vk::Queue) {
    let Some(d) = device_of(device.as_raw()) else { return };
    unsafe {
        (d.api.fp_v1_0().get_device_queue)(device, family, index, out);
        lock(&d.state).queues.insert(*out, family);
    }
}

unsafe extern "system" fn get_device_queue2(device: vk::Device, info: *const vk::DeviceQueueInfo2<'_>, out: *mut vk::Queue) {
    let Some(d) = device_of(device.as_raw()) else { return };
    unsafe {
        (d.api.fp_v1_1().get_device_queue2)(device, info, out);
        if !(*out).is_null() {
            lock(&d.state).queues.insert(*out, (*info).queue_family_index);
        }
    }
}

unsafe extern "system" fn create_image(device: vk::Device, info: *const vk::ImageCreateInfo<'_>, alloc: *const vk::AllocationCallbacks<'_>, out: *mut vk::Image) -> vk::Result {
    let Some(d) = device_of(device.as_raw()) else { return vk::Result::ERROR_INITIALIZATION_FAILED };
    let create = d.api.fp_v1_0().create_image;
    unsafe {
        let i = &*info;
        let follow = depth::is_depth(i.format)
            && i.image_type == vk::ImageType::TYPE_2D
            && i.mip_levels == 1
            && i.array_layers == 1
            && i.usage.contains(vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT);
        if !follow {
            let r = create(device, info, alloc, out);
            let colour = i.image_type == vk::ImageType::TYPE_2D
                && i.mip_levels == 1
                && i.array_layers == 1
                && i.samples == vk::SampleCountFlags::TYPE_1
                && i.usage.contains(vk::ImageUsageFlags::TRANSFER_SRC)
                && !depth::is_depth(i.format);
            if r == vk::Result::SUCCESS && colour {
                let extent = vk::Extent2D { width: i.extent.width, height: i.extent.height };
                lock(&d.hud).images.insert(*out, ColourInfo { format: i.format, extent });
            }
            return r;
        }
        let mut changed = *i;
        // Phone games say depth never leaves the graphics chip; here it does.
        changed.usage &= !vk::ImageUsageFlags::TRANSIENT_ATTACHMENT;
        changed.usage |= vk::ImageUsageFlags::TRANSFER_SRC;
        let r = create(device, &changed, alloc, out);
        if r != vk::Result::SUCCESS {
            return create(device, info, alloc, out);
        }
        let extent = vk::Extent2D { width: i.extent.width, height: i.extent.height };
        lock(&d.depth).images.insert(*out, ImageInfo { format: i.format, extent, samples: i.samples });
        r
    }
}

unsafe extern "system" fn destroy_image(device: vk::Device, image: vk::Image, alloc: *const vk::AllocationCallbacks<'_>) {
    let Some(d) = device_of(device.as_raw()) else { return };
    lock(&d.depth).images.remove(&image);
    lock(&d.hud).forget(image);
    unsafe { (d.api.fp_v1_0().destroy_image)(device, image, alloc) }
}

unsafe extern "system" fn create_image_view(device: vk::Device, info: *const vk::ImageViewCreateInfo<'_>, alloc: *const vk::AllocationCallbacks<'_>, out: *mut vk::ImageView) -> vk::Result {
    let Some(d) = device_of(device.as_raw()) else { return vk::Result::ERROR_INITIALIZATION_FAILED };
    unsafe {
        let r = (d.api.fp_v1_0().create_image_view)(device, info, alloc, out);
        if r == vk::Result::SUCCESS && depth::is_depth((*info).format) {
            let mut depth = lock(&d.depth);
            if depth.images.contains_key(&(*info).image) {
                depth.views.insert(*out, (*info).image);
            }
        } else if r == vk::Result::SUCCESS {
            let mut hud = lock(&d.hud);
            if hud.images.contains_key(&(*info).image) {
                hud.views.insert(*out, (*info).image);
            }
        }
        r
    }
}

unsafe extern "system" fn destroy_image_view(device: vk::Device, view: vk::ImageView, alloc: *const vk::AllocationCallbacks<'_>) {
    let Some(d) = device_of(device.as_raw()) else { return };
    lock(&d.depth).views.remove(&view);
    lock(&d.hud).views.remove(&view);
    unsafe { (d.api.fp_v1_0().destroy_image_view)(device, view, alloc) }
}

/// Both versions of render passes, by what they call the same things. Their
/// depth is kept after the pass even if the game has no more use for it.
macro_rules! make_render_pass {
    ($d:expr, $create:expr, $device:expr, $info:expr, $alloc:expr, $out:expr) => {{
        let i = &*$info;
        let mut attachments = match i.attachment_count {
            0 => vec![],
            n => std::slice::from_raw_parts(i.p_attachments, n as usize).to_vec(),
        };
        let subpasses = match i.subpass_count {
            0 => &[][..],
            n => std::slice::from_raw_parts(i.p_subpasses, n as usize),
        };
        let depth = subpasses
            .iter()
            .filter_map(|s| s.p_depth_stencil_attachment.as_ref())
            .map(|a| a.attachment as usize)
            .find(|a| attachments.get(*a).is_some_and(|a| depth::is_depth(a.format)));
        let Some(at) = depth else {
            let r = $create($device, $info, $alloc, $out);
            let last = match (&attachments[..], subpasses) {
                ([a], [s]) => {
                    a.samples == vk::SampleCountFlags::TYPE_1
                        && a.load_op != vk::AttachmentLoadOp::LOAD
                        && a.store_op == vk::AttachmentStoreOp::STORE
                        && s.color_attachment_count == 1
                        && s.input_attachment_count == 0
                        && s.p_resolve_attachments.is_null()
                }
                _ => false,
            };
            if r == vk::Result::SUCCESS && last {
                // The same again, but going on from what's there.
                let after = attachments[0].final_layout;
                attachments[0].load_op = vk::AttachmentLoadOp::LOAD;
                attachments[0].initial_layout = after;
                let mut changed = *i;
                changed.p_attachments = attachments.as_ptr();
                let mut again = vk::RenderPass::null();
                if $create($device, &changed, std::ptr::null(), &mut again) == vk::Result::SUCCESS {
                    lock(&$d.hud).passes.insert(*$out, (again, after));
                }
            }
            return r;
        };
        let a = &mut attachments[at];
        if a.samples == vk::SampleCountFlags::TYPE_1 {
            a.store_op = vk::AttachmentStoreOp::STORE;
        }
        let pass = PassInfo { attachment: at, after: a.final_layout, clears: a.load_op == vk::AttachmentLoadOp::CLEAR };
        let mut changed = *i;
        changed.p_attachments = attachments.as_ptr();
        let r = $create($device, &changed, $alloc, $out);
        if r == vk::Result::SUCCESS {
            lock(&$d.depth).passes.insert(*$out, pass);
        }
        r
    }};
}

unsafe extern "system" fn create_render_pass(device: vk::Device, info: *const vk::RenderPassCreateInfo<'_>, alloc: *const vk::AllocationCallbacks<'_>, out: *mut vk::RenderPass) -> vk::Result {
    let Some(d) = device_of(device.as_raw()) else { return vk::Result::ERROR_INITIALIZATION_FAILED };
    let create = d.api.fp_v1_0().create_render_pass;
    unsafe { make_render_pass!(d, create, device, info, alloc, out) }
}

unsafe extern "system" fn create_render_pass2(device: vk::Device, info: *const vk::RenderPassCreateInfo2<'_>, alloc: *const vk::AllocationCallbacks<'_>, out: *mut vk::RenderPass) -> vk::Result {
    let Some(d) = device_of(device.as_raw()) else { return vk::Result::ERROR_INITIALIZATION_FAILED };
    let Some(create) = d.create_render_pass2 else { return vk::Result::ERROR_EXTENSION_NOT_PRESENT };
    unsafe { make_render_pass!(d, create, device, info, alloc, out) }
}

unsafe extern "system" fn destroy_render_pass(device: vk::Device, pass: vk::RenderPass, alloc: *const vk::AllocationCallbacks<'_>) {
    let Some(d) = device_of(device.as_raw()) else { return };
    lock(&d.depth).passes.remove(&pass);
    if let Some((again, _)) = lock(&d.hud).passes.remove(&pass) {
        unsafe { d.api.destroy_render_pass(again, None) }
    }
    unsafe { (d.api.fp_v1_0().destroy_render_pass)(device, pass, alloc) }
}

unsafe extern "system" fn create_framebuffer(device: vk::Device, info: *const vk::FramebufferCreateInfo<'_>, alloc: *const vk::AllocationCallbacks<'_>, out: *mut vk::Framebuffer) -> vk::Result {
    let Some(d) = device_of(device.as_raw()) else { return vk::Result::ERROR_INITIALIZATION_FAILED };
    unsafe {
        let r = (d.api.fp_v1_0().create_framebuffer)(device, info, alloc, out);
        let i = &*info;
        if r == vk::Result::SUCCESS && i.layers == 1 {
            let mut depth = lock(&d.depth);
            if depth.passes.contains_key(&i.render_pass) {
                let later = i.flags.contains(vk::FramebufferCreateFlags::IMAGELESS) || i.attachment_count == 0;
                let views = if later { vec![] } else { std::slice::from_raw_parts(i.p_attachments, i.attachment_count as usize).to_vec() };
                depth.framebuffers.insert(*out, views);
            }
            drop(depth);
            let mut hud = lock(&d.hud);
            if hud.passes.contains_key(&i.render_pass) && i.attachment_count == 1 && !i.flags.contains(vk::FramebufferCreateFlags::IMAGELESS) {
                hud.framebuffers.insert(*out, *i.p_attachments);
            }
        }
        r
    }
}

unsafe extern "system" fn destroy_framebuffer(device: vk::Device, framebuffer: vk::Framebuffer, alloc: *const vk::AllocationCallbacks<'_>) {
    let Some(d) = device_of(device.as_raw()) else { return };
    lock(&d.depth).framebuffers.remove(&framebuffer);
    lock(&d.hud).framebuffers.remove(&framebuffer);
    unsafe { (d.api.fp_v1_0().destroy_framebuffer)(device, framebuffer, alloc) }
}

/// Remember what the pass starting on these commands draws depth to.
unsafe fn pass_begins(d: &DeviceData, c: vk::CommandBuffer, i: &vk::RenderPassBeginInfo<'_>) {
    let area = i.render_area.extent;
    let mut depth = lock(&d.depth);
    let found = depth.passes.get(&i.render_pass).copied().and_then(|pass| {
        let views = depth.framebuffers.get(&i.framebuffer)?;
        let view = match views.get(pass.attachment) {
            Some(v) => *v,
            None => unsafe {
                let mut next = i.p_next.cast::<vk::BaseInStructure<'_>>();
                loop {
                    let n = next.as_ref()?;
                    if n.s_type == vk::StructureType::RENDER_PASS_ATTACHMENT_BEGIN_INFO {
                        let a = &*next.cast::<vk::RenderPassAttachmentBeginInfo<'_>>();
                        break (pass.attachment < a.attachment_count as usize).then(|| *a.p_attachments.add(pass.attachment))?;
                    }
                    next = n.p_next;
                }
            },
        };
        let cleared = (pass.clears && pass.attachment < i.clear_value_count as usize)
            .then(|| unsafe { (*i.p_clear_values.add(pass.attachment)).depth_stencil.depth });
        depth::opened(&depth, view, pass.after, area, cleared)
    });
    if let Some(o) = found {
        depth.open.insert(c, o);
    }
    let known = found.and_then(|o| depth.images.get(&o.image)).copied();
    drop(depth);
    d.note(|| match (found, known) {
        (Some(o), Some(k)) => format!(
            "{}x{} render pass, depth {:?} in {}x{} {:?} {:?}, clear {:?}, left in {:?}",
            area.width, area.height, o.image, k.extent.width, k.extent.height, k.format, k.samples, o.cleared, o.layout
        ),
        _ => {
            let hud = lock(&d.hud);
            let kind = match hud.armed.contains_key(&c) {
                true => "ends in the window",
                false if hud.passes.contains_key(&i.render_pass) => "could be a last pass",
                false => "",
            };
            format!("{}x{} render pass, no depth to follow, {kind}", area.width, area.height)
        }
    });
}

/// See whether a pass is the one menus are drawn in.
unsafe fn hud_begins(d: &DeviceData, c: vk::CommandBuffer, i: &vk::RenderPassBeginInfo<'_>) {
    let mut hud = lock(&d.hud);
    hud.armed.remove(&c);
    WAITING.set(0);
    let Some(&(again, after)) = hud.passes.get(&i.render_pass) else { return };
    let Some(&view) = hud.framebuffers.get(&i.framebuffer) else { return };
    hud.arm(c, view, i.render_area, Resume::Pass { again, framebuffer: i.framebuffer, after });
}

/// What a draw needs, kept per thread: draws come by the thousand.
#[derive(Clone, Copy)]
struct Draws {
    device: usize,
    plain: vk::PFN_vkCmdDraw,
    indexed: vk::PFN_vkCmdDrawIndexed,
    indirect: vk::PFN_vkCmdDrawIndirect,
    indexed_indirect: vk::PFN_vkCmdDrawIndexedIndirect,
    update: vk::PFN_vkUpdateDescriptorSets,
}

thread_local! {
    static DRAWS: std::cell::Cell<Option<(u64, Draws)>> = const { std::cell::Cell::new(None) };
}

/// Goes up when a device goes away, so nothing kept outlives it.
static DEVICES_GONE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn draws(c: impl Handle) -> Option<Draws> {
    let c = c.as_raw();
    let now = DEVICES_GONE.load(std::sync::atomic::Ordering::Acquire);
    let device = key(c);
    if let Some((then, d)) = DRAWS.get().filter(|(then, d)| *then == now && d.device == device) {
        let _ = then;
        return Some(d);
    }
    let data = device_of(c)?;
    let f = data.api.fp_v1_0();
    let d = Draws { device, plain: f.cmd_draw, indexed: f.cmd_draw_indexed, indirect: f.cmd_draw_indirect, indexed_indirect: f.cmd_draw_indexed_indirect, update: f.update_descriptor_sets };
    DRAWS.set(Some((now, d)));
    Some(d)
}

/// The first draw of a possible last pass is in. If it was the triangle that
/// brings the world, stop the pass, copy, and carry on.
unsafe fn first_draw(c: vk::CommandBuffer, triangle: bool) {
    WAITING.set(0);
    let Some(d) = device_of(c.as_raw()) else { return };
    let armed = lock(&d.hud).armed.remove(&c);
    let Some(a) = armed else { return };
    // Not while holding the lock: writing a note takes one that others hold
    // while they wait for this one.
    d.note(|| format!("  first draw of the last pass: {}", if triangle { "the world" } else { "something else" }));
    if !triangle {
        return;
    }
    let mut hud = lock(&d.hud);
    unsafe {
        match a.resume {
            Resume::Pass { again, framebuffer, after } => {
                d.api.cmd_end_render_pass(c);
                hud.copy(&d.api, &d.memory, c, a.image, after);
                let begin = vk::RenderPassBeginInfo::default().render_pass(again).framebuffer(framebuffer).render_area(a.area);
                d.api.cmd_begin_render_pass(c, &begin, vk::SubpassContents::INLINE);
            }
            Resume::Rendering { view, layout, store } => {
                let (Some(begin), Some(end)) = (d.begin_rendering, d.end_rendering) else { return };
                end(c);
                hud.copy(&d.api, &d.memory, c, a.image, layout);
                let colour = [vk::RenderingAttachmentInfo::default().image_view(view).image_layout(layout).load_op(vk::AttachmentLoadOp::LOAD).store_op(store)];
                begin(c, &vk::RenderingInfo::default().render_area(a.area).layer_count(1).color_attachments(&colour));
            }
        }
    }
}

unsafe extern "system" fn draw_plain(c: vk::CommandBuffer, vertices: u32, instances: u32, first: u32, first_instance: u32) {
    let Some(d) = draws(c) else { return };
    unsafe {
        (d.plain)(c, vertices, instances, first, first_instance);
        if WAITING.get() == c.as_raw() {
            first_draw(c, vertices == 3 && instances == 1);
        }
    }
}

unsafe extern "system" fn draw_indexed(c: vk::CommandBuffer, indices: u32, instances: u32, first: u32, offset: i32, first_instance: u32) {
    let Some(d) = draws(c) else { return };
    unsafe {
        (d.indexed)(c, indices, instances, first, offset, first_instance);
        if WAITING.get() == c.as_raw() {
            first_draw(c, indices == 3 && instances == 1);
        }
    }
}

unsafe extern "system" fn draw_indirect(c: vk::CommandBuffer, buffer: vk::Buffer, offset: u64, count: u32, stride: u32) {
    let Some(d) = draws(c) else { return };
    unsafe {
        (d.indirect)(c, buffer, offset, count, stride);
        if WAITING.get() == c.as_raw() {
            first_draw(c, false);
        }
    }
}

unsafe extern "system" fn draw_indexed_indirect(c: vk::CommandBuffer, buffer: vk::Buffer, offset: u64, count: u32, stride: u32) {
    let Some(d) = draws(c) else { return };
    unsafe {
        (d.indexed_indirect)(c, buffer, offset, count, stride);
        if WAITING.get() == c.as_raw() {
            first_draw(c, false);
        }
    }
}

/// A compute shader that turns one window-sized image into another (the Mac
/// runtime rounds window corners like that) is given both together: 0 is
/// read, 1 is written.
unsafe extern "system" fn update_descriptor_sets(device: vk::Device, n: u32, writes: *const vk::WriteDescriptorSet<'_>, copies: u32, copied: *const vk::CopyDescriptorSet<'_>) {
    let Some(f) = draws(device) else { return };
    unsafe {
        if n == 2 {
            let (a, b) = (&*writes, &*writes.add(1));
            let storage = |w: &vk::WriteDescriptorSet<'_>| w.descriptor_type == vk::DescriptorType::STORAGE_IMAGE && w.descriptor_count == 1;
            if storage(a) && storage(b) && a.dst_set == b.dst_set && (a.dst_binding, b.dst_binding) == (0, 1) {
                if let Some(d) = device_of(device.as_raw()) {
                    let mut hud = lock(&d.hud);
                    let image = |w: &vk::WriteDescriptorSet<'_>| hud.views.get(&(*w.p_image_info).image_view).copied();
                    if let (Some(from), Some(to)) = (image(a), image(b)) {
                        hud.filled(from, to);
                    }
                }
            }
        }
        (f.update)(device, n, writes, copies, copied);
    }
}

unsafe extern "system" fn blit_image(c: vk::CommandBuffer, from: vk::Image, from_layout: vk::ImageLayout, to: vk::Image, to_layout: vk::ImageLayout, n: u32, regions: *const vk::ImageBlit, filter: vk::Filter) {
    let Some(d) = device_of(c.as_raw()) else { return };
    lock(&d.hud).filled(from, to);
    d.note(|| format!("  blit {from:?} to {to:?}"));
    unsafe { (d.api.fp_v1_0().cmd_blit_image)(c, from, from_layout, to, to_layout, n, regions, filter) }
}

unsafe extern "system" fn copy_image(c: vk::CommandBuffer, from: vk::Image, from_layout: vk::ImageLayout, to: vk::Image, to_layout: vk::ImageLayout, n: u32, regions: *const vk::ImageCopy) {
    let Some(d) = device_of(c.as_raw()) else { return };
    lock(&d.hud).filled(from, to);
    d.note(|| format!("  copy {from:?} to {to:?}"));
    unsafe { (d.api.fp_v1_0().cmd_copy_image)(c, from, from_layout, to, to_layout, n, regions) }
}

unsafe extern "system" fn begin_render_pass(c: vk::CommandBuffer, info: *const vk::RenderPassBeginInfo<'_>, contents: vk::SubpassContents) {
    let Some(d) = device_of(c.as_raw()) else { return };
    unsafe {
        hud_begins(&d, c, &*info);
        if contents != vk::SubpassContents::INLINE {
            WAITING.set(0);
        }
        pass_begins(&d, c, &*info);
        (d.api.fp_v1_0().cmd_begin_render_pass)(c, info, contents)
    }
}

unsafe extern "system" fn begin_render_pass2(c: vk::CommandBuffer, info: *const vk::RenderPassBeginInfo<'_>, begin: *const vk::SubpassBeginInfo<'_>) {
    let Some(d) = device_of(c.as_raw()) else { return };
    let Some(f) = d.begin_render_pass2 else { return };
    unsafe {
        hud_begins(&d, c, &*info);
        if (*begin).contents != vk::SubpassContents::INLINE {
            WAITING.set(0);
        }
        pass_begins(&d, c, &*info);
        f(c, info, begin)
    }
}

unsafe extern "system" fn end_render_pass(c: vk::CommandBuffer) {
    let Some(d) = device_of(c.as_raw()) else { return };
    unsafe {
        (d.api.fp_v1_0().cmd_end_render_pass)(c);
        lock(&d.depth).ended(&d.api, &d.memory, c);
    }
}

unsafe extern "system" fn end_render_pass2(c: vk::CommandBuffer, info: *const vk::SubpassEndInfo<'_>) {
    let Some(d) = device_of(c.as_raw()) else { return };
    let Some(f) = d.end_render_pass2 else { return };
    unsafe {
        f(c, info);
        lock(&d.depth).ended(&d.api, &d.memory, c);
    }
}

unsafe extern "system" fn begin_rendering(c: vk::CommandBuffer, info: *const vk::RenderingInfo<'_>) {
    let Some(d) = device_of(c.as_raw()) else { return };
    let Some(begin) = d.begin_rendering else { return };
    unsafe {
        let i = &*info;
        {
            let mut hud = lock(&d.hud);
            hud.armed.remove(&c);
            WAITING.set(0);
            let no_depth = i.p_depth_attachment.as_ref().is_none_or(|a| a.image_view.is_null()) && i.p_stencil_attachment.as_ref().is_none_or(|a| a.image_view.is_null());
            if no_depth && i.color_attachment_count == 1 && i.flags.is_empty() && i.layer_count == 1 && i.view_mask == 0 && i.p_next.is_null() {
                let a = &*i.p_color_attachments;
                if a.load_op != vk::AttachmentLoadOp::LOAD && a.resolve_mode.is_empty() && a.p_next.is_null() {
                    hud.arm(c, a.image_view, i.render_area, Resume::Rendering { view: a.image_view, layout: a.image_layout, store: a.store_op });
                }
            }
        }
        let Some(a) = i.p_depth_attachment.as_ref().filter(|a| !a.image_view.is_null()) else {
            d.note(|| {
                let load = (i.color_attachment_count > 0).then(|| (*i.p_color_attachments).load_op);
                let last = if WAITING.get() == c.as_raw() { ", ends in the window" } else { "" };
                let to = (i.color_attachment_count > 0).then(|| lock(&d.hud).views.get(&(*i.p_color_attachments).image_view).copied()).flatten();
                format!("{}x{} no depth to {to:?}, {} colours, {load:?}, {:?}{last}", i.render_area.extent.width, i.render_area.extent.height, i.color_attachment_count, i.flags)
            });
            return begin(c, info);
        };
        let cleared = (a.load_op == vk::AttachmentLoadOp::CLEAR).then(|| a.clear_value.depth_stencil.depth);
        let mut open = None;
        {
            let mut depth = lock(&d.depth);
            // A pass that carries on in other commands isn't over at its end.
            if !i.flags.contains(vk::RenderingFlags::SUSPENDING) && i.layer_count == 1 {
                open = depth::opened(&depth, a.image_view, a.image_layout, i.render_area.extent, cleared);
            }
            if let Some(o) = open {
                depth.open.insert(c, o);
            }
            let known = depth.views.get(&a.image_view).and_then(|v| depth.images.get(v)).copied();
            drop(depth);
            d.note(|| {
                let (w, h) = (i.render_area.extent.width, i.render_area.extent.height);
                let image = known.map_or("unknown".into(), |k| format!("{}x{} {:?} {:?}", k.extent.width, k.extent.height, k.format, k.samples));
                format!("{w}x{h} depth {:?} in {image}, {:?} (clear {cleared:?}) {:?}, {} colours, {:?}", a.image_view, a.load_op, a.store_op, i.color_attachment_count, i.flags)
            });
        }
        let wanted = open.is_some() && a.store_op != vk::AttachmentStoreOp::STORE && lock(&d.depth).wanted;
        if wanted {
            // The game is done with it after the pass, but the copy isn't.
            let mut kept = *a;
            kept.store_op = vk::AttachmentStoreOp::STORE;
            let mut changed = *i;
            changed.p_depth_attachment = &kept;
            return begin(c, &changed);
        }
        begin(c, info)
    }
}

unsafe extern "system" fn end_rendering(c: vk::CommandBuffer) {
    let Some(d) = device_of(c.as_raw()) else { return };
    let Some(end) = d.end_rendering else { return };
    unsafe {
        end(c);
        lock(&d.depth).ended(&d.api, &d.memory, c);
    }
}

unsafe extern "system" fn create_swapchain(device: vk::Device, info: *const vk::SwapchainCreateInfoKHR<'_>, alloc: *const vk::AllocationCallbacks<'_>, out: *mut vk::SwapchainKHR) -> vk::Result {
    let Some(d) = device_of(device.as_raw()) else { return vk::Result::ERROR_INITIALIZATION_FAILED };
    unsafe {
        let mut changed = *info;
        let needed = vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::COLOR_ATTACHMENT;
        let supported = d
            .instance
            .capabilities
            .and_then(|f| {
                let mut c = vk::SurfaceCapabilitiesKHR::default();
                (f(d.physical, changed.surface, &mut c) == vk::Result::SUCCESS).then_some(c.supported_usage_flags)
            })
            .unwrap_or_default();
        let target = Target::new(&changed).filter(|_| supported.contains(needed));
        if target.is_some() {
            changed.image_usage |= needed;
        }
        let create = d.swapchain.create_swapchain_khr;
        let mut r = create(device, &changed, alloc, out);
        let mut target = target;
        if r != vk::Result::SUCCESS && target.is_some() {
            // Better a plain picture than none.
            target = None;
            r = create(device, info, alloc, out);
        }
        if r != vk::Result::SUCCESS {
            return r;
        }
        let Some(target) = target else {
            say(format_args!("no effects on this window ({:?}, {:?})", (*info).image_format, (*info).image_color_space));
            return r;
        };
        let mut n = 0;
        let list = d.swapchain.get_swapchain_images_khr;
        if list(device, *out, &mut n, std::ptr::null_mut()) != vk::Result::SUCCESS {
            return r;
        }
        let mut images = vec![vk::Image::null(); n as usize];
        if list(device, *out, &mut n, images.as_mut_ptr()) != vk::Result::SUCCESS {
            return r;
        }
        images.truncate(n as usize);
        lock(&d.depth).window = Some(target.extent);
        {
            let mut hud = lock(&d.hud);
            hud.size = Some(target.extent);
            for &image in &images {
                hud.window.insert(image);
                hud.images.insert(image, ColourInfo { format: target.format, extent: target.extent });
            }
        }
        lock(&d.state).swapchains.insert(*out, Swapchain { target, images, effects: None, failed: false, keeper: Keeper::default(), menu: Default::default() });
        r
    }
}

unsafe extern "system" fn destroy_swapchain(device: vk::Device, swapchain: vk::SwapchainKHR, alloc: *const vk::AllocationCallbacks<'_>) {
    let Some(d) = device_of(device.as_raw()) else { return };
    let gone = lock(&d.state).swapchains.remove(&swapchain);
    unsafe {
        if let Some(s) = gone {
            {
                let mut hud = lock(&d.hud);
                s.images.iter().for_each(|i| hud.forget(*i));
            }
            if let Some(e) = s.effects {
                e.destroy(&d.api);
            }
        }
        (d.swapchain.destroy_swapchain_khr)(device, swapchain, alloc);
    }
}

unsafe extern "system" fn queue_present(queue: vk::Queue, info: *const vk::PresentInfoKHR<'_>) -> vk::Result {
    let Some(d) = device_of(queue.as_raw()) else { return vk::Result::ERROR_DEVICE_LOST };
    let present = d.swapchain.queue_present_khr;
    // A bug here must not take the game down with it.
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { draw(&d, queue, &*info) })).unwrap_or(None);
    unsafe {
        match done {
            Some(semaphore) => {
                let mut changed = *info;
                changed.wait_semaphore_count = 1;
                changed.p_wait_semaphores = &semaphore;
                present(queue, &changed)
            }
            None => present(queue, info),
        }
    }
}

/// Run the effects over the picture about to be shown. Returns what its
/// showing must wait for instead of the game's own semaphores, or None if
/// nothing was submitted.
unsafe fn draw(d: &DeviceData, queue: vk::Queue, info: &vk::PresentInfoKHR<'_>) -> Option<vk::Semaphore> {
    if info.swapchain_count != 1 {
        return None;
    }
    let (swapchain, index) = unsafe { (*info.p_swapchains, *info.p_image_indices) };
    let mut state = lock(&d.state);
    let state = &mut *state;
    if let Some(t) = &d.trace {
        let mut t = lock(t);
        t.frame += 1;
        if !t.lines.is_empty() {
            say(format_args!("one frame's passes:\n  {}", t.lines.join("\n  ")));
            t.lines.clear();
        }
    }
    let mut config = state.config.current(std::time::Instant::now()).clone();
    let s = state.swapchains.get_mut(&swapchain)?;
    // The menu first: what's chosen in it counts from this frame on.
    let menu = (config.overlay && !s.failed && s.menu.wanted(&config)).then(|| {
        let before = config.clone();
        let failed = s.keeper.chain.as_ref().map_or(0, |c| c.report.failed.len());
        let drawing = s.menu.run(s.target.extent, &mut config, state.config.folder(), s.keeper.busy(), failed);
        if config != before {
            state.config.change(config.clone());
        }
        drawing
    });
    let config = &config;
    {
        let report = state.config.folder().map(|f| f.join("reshade.json"));
        let target = s.target;
        let frames = s.images.len();
        let preset = if config.enabled { &*config.preset } else { "" };
        s.keeper.tick(preset, &config.shaders, report.as_deref(), || {
            let p = unsafe { d.instance.api.get_physical_device_properties(d.physical) };
            crate::reshade::run::Order {
                d: d.api.clone(),
                memory: d.memory,
                extent: target.extent,
                format: target.format,
                frames,
                vendor: p.vendor_id,
                device: p.device_id,
                folder: Default::default(),
                name: String::new(),
                preset: Default::default(),
                stop: Default::default(),
            }
        });
    }
    let scene = {
        let mut depth = lock(&d.depth);
        depth.wanted = (config.needs_depth() || s.keeper.chain.as_ref().is_some_and(|c| c.wants_depth)) && s.target.deep_alpha();
        unsafe { depth.shown(&d.api) };
        depth.current().filter(|_| depth.wanted).and_then(|c| {
            depth::top_of(s.target.extent, c.area).map(|top| (Scene { view: c.view, area: c.area, reversed: c.reversed }, top))
        })
    };
    let world = {
        let mut hud = lock(&d.hud);
        hud.wanted = config.enabled && config.clean_menus;
        unsafe { hud.shown(&d.api) };
        s.images
            .get(index as usize)
            .and_then(|i| hud.world(*i))
            // Only at the window's own resolution can the two be compared.
            .filter(|w| w.extent.width == s.target.extent.width)
            .and_then(|w| depth::top_of(s.target.extent, w.extent).map(|top| (w.view, top)))
    };
    let top = scene.as_ref().map(|s| s.1).or(world.map(|w| w.1)).unwrap_or(0.0);
    let mut passes = crate::effects::passes(config, scene.is_some(), world.is_some(), s.keeper.chain.is_some());
    if menu.is_some() && passes.is_empty() {
        passes.push(crate::effects::Pass::Plain);
    }
    if passes.is_empty() {
        return None;
    }
    if s.failed {
        return None;
    }
    if s.effects.is_none() {
        let family = *state.queues.get(&queue)?;
        if !d.families.get(family as usize)?.queue_flags.contains(vk::QueueFlags::GRAPHICS) {
            s.failed = true;
            say("this game shows its picture from a queue that can't draw; no effects");
            return None;
        }
        match unsafe { Effects::new(&d.api, &d.memory, family, s.target, &s.images) } {
            Ok(e) => {
                say(format_args!("effects ready at {}x{}", s.target.extent.width, s.target.extent.height));
                s.effects = Some(e);
            }
            Err(e) => {
                s.failed = true;
                say(format_args!("couldn't set up effects: {e}"));
                return None;
            }
        }
    }
    let waits = match info.wait_semaphore_count {
        0 => &[][..],
        n => unsafe { std::slice::from_raw_parts(info.p_wait_semaphores, n as usize) },
    };
    match unsafe { s.effects.as_mut()?.draw(&d.api, queue, index as usize, waits, config, &passes, scene.as_ref().map(|s| &s.0), world.map(|w| w.0), top, s.keeper.chain.as_mut(), menu, state.config.snapshot()) } {
        Ok(semaphore) => Some(semaphore),
        Err(e) => {
            s.failed = true;
            say(format_args!("effects stopped: {e}"));
            None
        }
    }
}
