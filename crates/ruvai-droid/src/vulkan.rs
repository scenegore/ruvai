//! M4: Vulkan's Android surface on X11.
//!
//! The engine talks to the host's Vulkan loader directly (`libvulkan.so` maps
//! to `libvulkan.so.1`); only the window system differs. Android apps make
//! their surface with `VK_KHR_android_surface` from an `ANativeWindow*`; here:
//! - `vkEnumerateInstanceExtensionProperties` also lists
//!   `VK_KHR_android_surface` (when the host has `VK_KHR_xlib_surface`),
//! - `vkCreateInstance` enables `VK_KHR_xlib_surface` in its place,
//! - `vkCreateAndroidSurfaceKHR` becomes `vkCreateXlibSurfaceKHR` on our
//!   window (see [`crate::window`]),
//! - `vkGetInstanceProcAddr` hands out these and passes the rest through.
//!
//! Swapchains and formats are the host driver's own; the engine queries them
//! like any app. `vkGetDeviceProcAddr` hands out two wrappers: presents are
//! counted (frames per second for the run's report), and the swapchain's
//! present mode can be swapped for mailbox when the frame rate is unlocked
//! ([`set_unlocked`]): the engine draws as fast as it likes and the newest
//! frame is shown at each refresh, without tearing.

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::OnceLock;

type VkResult = i32;
const VK_SUCCESS: VkResult = 0;
const VK_INCOMPLETE: VkResult = 5;
/// The image works but doesn't match the surface ideally (on X11: something
/// is drawn over a fullscreen window, as our text-box overlay is).
const VK_SUBOPTIMAL_KHR: VkResult = 1000001003;
const VK_ERROR_INITIALIZATION_FAILED: VkResult = -3;
const VK_ERROR_EXTENSION_NOT_PRESENT: VkResult = -7;
const VK_STRUCTURE_TYPE_XLIB_SURFACE_CREATE_INFO_KHR: u32 = 1000004000;

const ANDROID_SURFACE: &CStr = c"VK_KHR_android_surface";
const XLIB_SURFACE: &CStr = c"VK_KHR_xlib_surface";

type Gipa = extern "C" fn(*mut c_void, *const c_char) -> *mut c_void;
type EnumExt = extern "C" fn(*const c_char, *mut u32, *mut ExtensionProperties) -> VkResult;
type CreateInstance = extern "C" fn(*const InstanceCreateInfo, *const c_void, *mut *mut c_void) -> VkResult;
type CreateXlibSurface = extern "C" fn(*mut c_void, *const XlibSurfaceCreateInfo, *const c_void, *mut u64) -> VkResult;

/// `VkExtensionProperties`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ExtensionProperties {
    name: [c_char; 256],
    spec_version: u32,
}

/// `VkInstanceCreateInfo`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct InstanceCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    app_info: *const c_void,
    layer_count: u32,
    layers: *const *const c_char,
    extension_count: u32,
    extensions: *const *const c_char,
}

/// `VkAndroidSurfaceCreateInfoKHR`.
#[repr(C)]
pub struct AndroidSurfaceCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    window: *mut c_void,
}

/// `VkXlibSurfaceCreateInfoKHR`.
#[repr(C)]
pub struct XlibSurfaceCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    dpy: *mut c_void,
    window: std::ffi::c_ulong,
}

/// The host loader.
fn host_lib() -> usize {
    static L: OnceLock<usize> = OnceLock::new();
    *L.get_or_init(|| unsafe { libc::dlopen(c"libvulkan.so.1".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) as usize })
}

/// A function the host loader exports.
fn host_export(name: &CStr) -> usize {
    match host_lib() {
        0 => 0,
        l => unsafe { libc::dlsym(l as *mut c_void, name.as_ptr()) as usize },
    }
}

/// The host loader's `vkGetInstanceProcAddr`.
fn host_gipa() -> Option<Gipa> {
    static G: OnceLock<usize> = OnceLock::new();
    let p = *G.get_or_init(|| host_export(c"vkGetInstanceProcAddr"));
    (p != 0).then(|| unsafe { std::mem::transmute::<usize, Gipa>(p) })
}

/// A wrapped function's host version: from `vkGetDeviceProcAddr` if the
/// engine went that way, else the loader's export.
fn host_fn(slot: &AtomicUsize, name: &CStr) -> usize {
    match slot.load(Ordering::SeqCst) {
        0 => {
            let p = host_export(name);
            slot.store(p, Ordering::SeqCst);
            p
        }
        p => p,
    }
}

fn host<T: Copy>(instance: *mut c_void, name: &CStr) -> Option<T> {
    let p = host_gipa()?(instance, name.as_ptr());
    (!p.is_null()).then(|| unsafe { std::mem::transmute_copy(&p) })
}

/// The host's instance extensions (no layer).
fn host_extensions() -> Vec<ExtensionProperties> {
    let Some(f) = host::<EnumExt>(std::ptr::null_mut(), c"vkEnumerateInstanceExtensionProperties") else { return vec![] };
    let mut n = 0u32;
    if f(std::ptr::null(), &mut n, std::ptr::null_mut()) != VK_SUCCESS {
        return vec![];
    }
    let mut v = vec![ExtensionProperties { name: [0; 256], spec_version: 0 }; n as usize];
    f(std::ptr::null(), &mut n, v.as_mut_ptr());
    v.truncate(n as usize);
    v
}

fn ext_name(e: &ExtensionProperties) -> &CStr {
    unsafe { CStr::from_ptr(e.name.as_ptr()) }
}

/// What the engine sees: the host's list, plus `VK_KHR_android_surface`
/// when X11 surfaces are available to stand in for it.
fn our_extensions() -> Vec<ExtensionProperties> {
    let mut v = host_extensions();
    if v.iter().any(|e| ext_name(e) == XLIB_SURFACE) && !v.iter().any(|e| ext_name(e) == ANDROID_SURFACE) {
        let mut e = ExtensionProperties { name: [0; 256], spec_version: 6 };
        for (i, b) in ANDROID_SURFACE.to_bytes().iter().enumerate() {
            e.name[i] = *b as c_char;
        }
        v.push(e);
    }
    v
}

extern "C" fn enumerate_instance_extension_properties(layer: *const c_char, count: *mut u32, props: *mut ExtensionProperties) -> VkResult {
    if !layer.is_null() {
        return host::<EnumExt>(std::ptr::null_mut(), c"vkEnumerateInstanceExtensionProperties").map(|f| f(layer, count, props)).unwrap_or(VK_ERROR_INITIALIZATION_FAILED);
    }
    let list = our_extensions();
    if count.is_null() {
        return VK_ERROR_INITIALIZATION_FAILED;
    }
    if props.is_null() {
        unsafe { *count = list.len() as u32 };
        return VK_SUCCESS;
    }
    let room = unsafe { *count } as usize;
    let n = room.min(list.len());
    unsafe {
        std::ptr::copy_nonoverlapping(list.as_ptr(), props, n);
        *count = n as u32;
    }
    if n < list.len() { VK_INCOMPLETE } else { VK_SUCCESS }
}

/// The extension names to enable on the host: Android's surface becomes
/// Xlib's (once).
fn translate_extensions(names: &[&CStr]) -> Vec<CString> {
    let mut out: Vec<CString> = Vec::new();
    for n in names {
        let n = if *n == ANDROID_SURFACE { XLIB_SURFACE } else { n };
        if !out.iter().any(|o| o.as_c_str() == n) {
            out.push(n.to_owned());
        }
    }
    out
}

extern "C" fn create_instance(info: *const InstanceCreateInfo, alloc: *const c_void, instance: *mut *mut c_void) -> VkResult {
    let Some(f) = host::<CreateInstance>(std::ptr::null_mut(), c"vkCreateInstance") else { return VK_ERROR_INITIALIZATION_FAILED };
    if info.is_null() {
        return f(info, alloc, instance);
    }
    let mut ci = unsafe { *info };
    let names: Vec<&CStr> = (0..ci.extension_count as usize).map(|i| unsafe { CStr::from_ptr(*ci.extensions.add(i)) }).collect();
    let owned = translate_extensions(&names);
    let ptrs: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
    ci.extension_count = ptrs.len() as u32;
    ci.extensions = ptrs.as_ptr();
    f(&ci, alloc, instance)
}

extern "C" fn create_android_surface(instance: *mut c_void, info: *const AndroidSurfaceCreateInfo, alloc: *const c_void, surface: *mut u64) -> VkResult {
    let Some(f) = host::<CreateXlibSurface>(instance, c"vkCreateXlibSurfaceKHR") else { return VK_ERROR_EXTENSION_NOT_PRESENT };
    let win = if info.is_null() { std::ptr::null_mut() } else { unsafe { (*info).window } };
    let Some(xwin) = crate::window::x_window_of(win) else { return VK_ERROR_INITIALIZATION_FAILED };
    let x = XlibSurfaceCreateInfo { s_type: VK_STRUCTURE_TYPE_XLIB_SURFACE_CREATE_INFO_KHR, p_next: std::ptr::null(), flags: 0, dpy: crate::window::x_display(), window: xwin };
    f(instance, &x, alloc, surface)
}

// ── Frame rate ──────────────────────────────────────────────────────────────

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

static UNLOCKED: AtomicBool = AtomicBool::new(false);
static FRAMES: AtomicU64 = AtomicU64::new(0);
static HOST_GDPA: AtomicUsize = AtomicUsize::new(0);
static HOST_PRESENT: AtomicUsize = AtomicUsize::new(0);
static HOST_ACQUIRE: AtomicUsize = AtomicUsize::new(0);
static HOST_ACQUIRE2: AtomicUsize = AtomicUsize::new(0);
static HOST_CREATE_SWAPCHAIN: AtomicUsize = AtomicUsize::new(0);
/// The present mode of the last swapchain (for the report).
pub static PRESENT_MODE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

const PRESENT_MODE_IMMEDIATE: u32 = 0;
const PRESENT_MODE_MAILBOX: u32 = 1;
const PRESENT_MODE_FIFO: u32 = 2;
const PRESENT_MODE_FIFO_RELAXED: u32 = 3;

/// Let the engine draw faster than the display (mailbox instead of vsync).
pub fn set_unlocked(on: bool) {
    UNLOCKED.store(on, Ordering::SeqCst);
}

/// Frames presented so far.
pub fn frames() -> u64 {
    FRAMES.load(Ordering::Relaxed)
}

pub fn present_mode_name(m: i32) -> &'static str {
    match m {
        0 => "immediate",
        1 => "mailbox",
        2 => "fifo (vsync)",
        3 => "fifo relaxed",
        _ => "?",
    }
}

type Gdpa = extern "C" fn(*mut c_void, *const c_char) -> *mut c_void;
type QueuePresent = extern "C" fn(*mut c_void, *const c_void) -> VkResult;
type CreateSwapchain = extern "C" fn(*mut c_void, *const u8, *const c_void, *mut u64) -> VkResult;

/// `VkSwapchainCreateInfoKHR.presentMode`.
const SWAPCHAIN_PRESENT_MODE_OFFSET: usize = 88;
const SWAPCHAIN_CREATE_INFO_SIZE: usize = 104;

/// Android drivers practically never report VK_SUBOPTIMAL_KHR, and the
/// engine treats it as an error (it crashed typing in a fullscreen game, when
/// the text-box overlay went over the window). The image is fine: say so.
fn hide_suboptimal(r: VkResult) -> VkResult {
    if r == VK_SUBOPTIMAL_KHR { VK_SUCCESS } else { r }
}

extern "C" fn queue_present(queue: *mut c_void, info: *const c_void) -> VkResult {
    FRAMES.fetch_add(1, Ordering::Relaxed);
    let f: QueuePresent = unsafe { std::mem::transmute(host_fn(&HOST_PRESENT, c"vkQueuePresentKHR")) };
    hide_suboptimal(f(queue, info))
}

type AcquireNextImage = extern "C" fn(*mut c_void, u64, u64, u64, u64, *mut u32) -> VkResult;
type AcquireNextImage2 = extern "C" fn(*mut c_void, *const c_void, *mut u32) -> VkResult;

extern "C" fn acquire_next_image(device: *mut c_void, swapchain: u64, timeout: u64, semaphore: u64, fence: u64, index: *mut u32) -> VkResult {
    let f: AcquireNextImage = unsafe { std::mem::transmute(host_fn(&HOST_ACQUIRE, c"vkAcquireNextImageKHR")) };
    hide_suboptimal(f(device, swapchain, timeout, semaphore, fence, index))
}

extern "C" fn acquire_next_image2(device: *mut c_void, info: *const c_void, index: *mut u32) -> VkResult {
    let f: AcquireNextImage2 = unsafe { std::mem::transmute(host_fn(&HOST_ACQUIRE2, c"vkAcquireNextImage2KHR")) };
    hide_suboptimal(f(device, info, index))
}

extern "C" fn create_swapchain(device: *mut c_void, info: *const u8, alloc: *const c_void, swapchain: *mut u64) -> VkResult {
    let f: CreateSwapchain = unsafe { std::mem::transmute(host_fn(&HOST_CREATE_SWAPCHAIN, c"vkCreateSwapchainKHR")) };
    if info.is_null() {
        return f(device, info, alloc, swapchain);
    }
    let mut ci = [0u8; SWAPCHAIN_CREATE_INFO_SIZE];
    unsafe { std::ptr::copy_nonoverlapping(info, ci.as_mut_ptr(), SWAPCHAIN_CREATE_INFO_SIZE) };
    let asked = u32::from_ne_bytes(ci[SWAPCHAIN_PRESENT_MODE_OFFSET..][..4].try_into().unwrap());
    // Immediate (tearing) flips crash GNOME Shell under Xwayland (mutter 51:
    // heap corruption in its presentation callback), and mailbox is just as
    // uncapped without tearing, so never pass immediate through.
    let to_mailbox = asked == PRESENT_MODE_IMMEDIATE
        || (UNLOCKED.load(Ordering::SeqCst) && (asked == PRESENT_MODE_FIFO || asked == PRESENT_MODE_FIFO_RELAXED));
    if to_mailbox {
        ci[SWAPCHAIN_PRESENT_MODE_OFFSET..][..4].copy_from_slice(&PRESENT_MODE_MAILBOX.to_ne_bytes());
        let r = f(device, ci.as_ptr(), alloc, swapchain);
        if r == VK_SUCCESS {
            PRESENT_MODE.store(PRESENT_MODE_MAILBOX as i32, Ordering::SeqCst);
            return r;
        }
        if asked == PRESENT_MODE_IMMEDIATE {
            // No mailbox here: vsync rather than tearing.
            ci[SWAPCHAIN_PRESENT_MODE_OFFSET..][..4].copy_from_slice(&PRESENT_MODE_FIFO.to_ne_bytes());
            PRESENT_MODE.store(PRESENT_MODE_FIFO as i32, Ordering::SeqCst);
            return f(device, ci.as_ptr(), alloc, swapchain);
        }
        // The driver doesn't offer mailbox here: keep the engine's choice.
    }
    PRESENT_MODE.store(asked as i32, Ordering::SeqCst);
    f(device, info, alloc, swapchain)
}

extern "C" fn get_device_proc_addr(device: *mut c_void, name: *const c_char) -> *mut c_void {
    let gdpa = host_fn(&HOST_GDPA, c"vkGetDeviceProcAddr");
    if gdpa == 0 || name.is_null() {
        return std::ptr::null_mut();
    }
    let host: Gdpa = unsafe { std::mem::transmute(gdpa) };
    let real = host(device, name);
    if real.is_null() {
        return real;
    }
    match unsafe { CStr::from_ptr(name) }.to_bytes() {
        b"vkQueuePresentKHR" => {
            HOST_PRESENT.store(real as usize, Ordering::SeqCst);
            queue_present as *mut c_void
        }
        b"vkCreateSwapchainKHR" => {
            HOST_CREATE_SWAPCHAIN.store(real as usize, Ordering::SeqCst);
            create_swapchain as *mut c_void
        }
        b"vkAcquireNextImageKHR" => {
            HOST_ACQUIRE.store(real as usize, Ordering::SeqCst);
            acquire_next_image as *mut c_void
        }
        b"vkAcquireNextImage2KHR" => {
            HOST_ACQUIRE2.store(real as usize, Ordering::SeqCst);
            acquire_next_image2 as *mut c_void
        }
        _ => real,
    }
}

extern "C" fn get_instance_proc_addr(instance: *mut c_void, name: *const c_char) -> *mut c_void {
    if !name.is_null() && unsafe { CStr::from_ptr(name) }.to_bytes() == b"vkGetDeviceProcAddr" {
        let real = host_gipa().map(|g| g(instance, name)).unwrap_or(std::ptr::null_mut());
        if real.is_null() {
            return real;
        }
        HOST_GDPA.store(real as usize, Ordering::SeqCst);
        return get_device_proc_addr as *mut c_void;
    }
    if !name.is_null() {
        let n = unsafe { CStr::from_ptr(name) }.to_string_lossy();
        if let Some(a) = symbols().get(n.as_ref()) {
            return *a as *mut c_void;
        }
    }
    host_gipa().map(|g| g(instance, name)).unwrap_or(std::ptr::null_mut())
}

/// Names this module provides, for the loader's symbol table (and for
/// `dlsym` on the engine's `libvulkan.so` handle).
pub fn symbols() -> &'static HashMap<&'static str, u64> {
    static S: OnceLock<HashMap<&'static str, u64>> = OnceLock::new();
    S.get_or_init(|| {
        let f = |p: *const ()| p as u64;
        HashMap::from([
            ("vkGetInstanceProcAddr", f(get_instance_proc_addr as *const ())),
            ("vkEnumerateInstanceExtensionProperties", f(enumerate_instance_extension_properties as *const ())),
            ("vkCreateInstance", f(create_instance as *const ())),
            ("vkCreateAndroidSurfaceKHR", f(create_android_surface as *const ())),
            ("vkGetDeviceProcAddr", f(get_device_proc_addr as *const ())),
            ("vkQueuePresentKHR", f(queue_present as *const ())),
            ("vkCreateSwapchainKHR", f(create_swapchain as *const ())),
            ("vkAcquireNextImageKHR", f(acquire_next_image as *const ())),
            ("vkAcquireNextImage2KHR", f(acquire_next_image2 as *const ())),
        ])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_surface_becomes_xlib_once() {
        let out = translate_extensions(&[c"VK_KHR_surface", ANDROID_SURFACE, XLIB_SURFACE]);
        let names: Vec<&str> = out.iter().map(|c| c.to_str().unwrap()).collect();
        assert_eq!(names, ["VK_KHR_surface", "VK_KHR_xlib_surface"]);
    }

    #[test]
    fn layout_matches_vulkan_headers() {
        assert_eq!(std::mem::size_of::<ExtensionProperties>(), 260);
        assert_eq!(std::mem::size_of::<InstanceCreateInfo>(), 64);
        assert_eq!(std::mem::offset_of!(AndroidSurfaceCreateInfo, window), 24);
        assert_eq!(std::mem::offset_of!(XlibSurfaceCreateInfo, window), 32);
    }
}
