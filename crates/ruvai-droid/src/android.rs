//! libandroid: the parts of Android's NDK system library the engine imports
//! that don't need a window. Assets (`AAssetManager`/`AAsset`, read from the
//! APK), device configuration (`AConfiguration`) and the event loop
//! (`ALooper`, on epoll + eventfd).
//!
//! `ANativeWindow`, `AImageReader` and mediandk are M4 (platform) and stay
//! labelled stubs until then.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::io::{Read, Write};
use std::os::fd::IntoRawFd;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// Symbols this module provides, for [`crate::bionic::resolve`].
pub fn symbols() -> Vec<(&'static str, u64)> {
    let f = |p: *const ()| p as u64;
    vec![
        ("AAssetManager_fromJava", f(asset_manager_from_java as *const ())),
        ("AAssetManager_open", f(asset_manager_open as *const ())),
        ("AAsset_getLength", f(asset_get_length as *const ())),
        ("AAsset_getLength64", f(asset_get_length as *const ())),
        ("AAsset_getBuffer", f(asset_get_buffer as *const ())),
        ("AAsset_read", f(asset_read as *const ())),
        ("AAsset_seek", f(asset_seek as *const ())),
        ("AAsset_seek64", f(asset_seek as *const ())),
        ("AAsset_getRemainingLength", f(asset_remaining as *const ())),
        ("AAsset_getRemainingLength64", f(asset_remaining as *const ())),
        ("AAsset_openFileDescriptor", f(asset_open_fd as *const ())),
        ("AAsset_openFileDescriptor64", f(asset_open_fd as *const ())),
        ("AAsset_close", f(asset_close as *const ())),
        ("AConfiguration_new", f(config_new as *const ())),
        ("AConfiguration_delete", f(config_delete as *const ())),
        ("AConfiguration_fromAssetManager", f(config_from_asset_manager as *const ())),
        ("AConfiguration_getLanguage", f(config_language as *const ())),
        ("AConfiguration_getCountry", f(config_country as *const ())),
        ("AConfiguration_getNavHidden", f(config_nav_hidden as *const ())),
        ("AConfiguration_getScreenSize", f(config_screen_size as *const ())),
        ("AConfiguration_getScreenWidthDp", f(config_width_dp as *const ())),
        ("AConfiguration_getScreenHeightDp", f(config_height_dp as *const ())),
        ("ALooper_prepare", f(looper_prepare as *const ())),
        ("ALooper_forThread", f(looper_for_thread as *const ())),
        ("ALooper_acquire", f(looper_acquire as *const ())),
        ("ALooper_release", f(looper_release as *const ())),
        ("ALooper_addFd", f(looper_add_fd as *const ())),
        ("ALooper_removeFd", f(looper_remove_fd as *const ())),
        ("ALooper_pollOnce", f(looper_poll_once as *const ())),
        ("ALooper_pollAll", f(looper_poll_all as *const ())),
        ("ALooper_wake", f(looper_wake as *const ())),
    ]
}

// ── Assets ──────────────────────────────────────────────────────────────────

/// The APKs assets are read from, in search order (base APK first), with
/// their zip index read once (an APK has thousands of entries).
fn apks() -> &'static Mutex<Vec<(PathBuf, Option<zip::ZipArchive<std::fs::File>>)>> {
    static A: OnceLock<Mutex<Vec<(PathBuf, Option<zip::ZipArchive<std::fs::File>>)>>> = OnceLock::new();
    A.get_or_init(Default::default)
}

/// Tell the runtime which APK(s) hold the app's `assets/` folder.
pub fn set_apks(paths: &[PathBuf]) {
    *apks().lock().unwrap() = paths.iter().map(|p| (p.clone(), None)).collect();
}

/// The one asset manager every `AAssetManager_fromJava` returns.
static ASSET_MANAGER: u8 = 0;

struct Asset {
    data: Vec<u8>,
    pos: usize,
    /// Where the bytes sit uncompressed inside an APK, if they do.
    stored: Option<(PathBuf, u64)>,
}

/// Look `name` up under `assets/` in each APK.
/// The mod overlay (paths as under the APK's `assets/`): its files win over
/// the APK's, for the engine reads assets both as files and through here.
static OVERLAY: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

pub fn set_overlay(dir: &std::path::Path) {
    let _ = OVERLAY.set(dir.to_path_buf());
}

fn find_asset(name: &str) -> Option<Asset> {
    let rel = name.trim_start_matches('/');
    let mut found = find_raw(rel)?;
    // ETC1 sky faces draw black on desktop GPUs: hand them over decoded.
    if crate::ktx::is_sky(rel) {
        static DONE: Mutex<Vec<(String, std::sync::Arc<Vec<u8>>)>> = Mutex::new(Vec::new());
        let cached = DONE.lock().unwrap().iter().find(|(n, _)| n == rel).map(|(_, d)| d.clone());
        let data = cached.or_else(|| {
            let d = std::sync::Arc::new(crate::ktx::etc1_to_rgba(&found.data)?);
            DONE.lock().unwrap().push((rel.to_string(), d.clone()));
            Some(d)
        });
        if let Some(d) = data {
            found = Asset { data: d.to_vec(), pos: 0, stored: None };
        }
    }
    Some(found)
}

fn find_raw(rel: &str) -> Option<Asset> {
    if let Some(dir) = OVERLAY.get() {
        if !rel.split('/').any(|c| c == "..") {
            if let Ok(data) = std::fs::read(dir.join(rel)) {
                return Some(Asset { data, pos: 0, stored: None });
            }
        }
    }
    let name = format!("assets/{rel}");
    for (apk, zip) in apks().lock().unwrap().iter_mut() {
        if zip.is_none() {
            *zip = std::fs::File::open(&*apk).ok().and_then(|f| zip::ZipArchive::new(f).ok());
        }
        let Some(z) = zip.as_mut() else { continue };
        let Ok(mut e) = z.by_name(&name) else { continue };
        let stored = (e.compression() == zip::CompressionMethod::Stored).then(|| e.data_start()).flatten().map(|s| (apk.clone(), s));
        let mut data = Vec::with_capacity(e.size() as usize);
        if e.read_to_end(&mut data).is_ok() {
            return Some(Asset { data, pos: 0, stored });
        }
    }
    None
}

extern "C" fn asset_manager_from_java(_env: *mut c_void, _obj: *mut c_void) -> *const c_void {
    &ASSET_MANAGER as *const u8 as *const c_void
}

extern "C" fn asset_manager_open(_mgr: *const c_void, name: *const c_char, _mode: c_int) -> *mut c_void {
    if name.is_null() {
        return std::ptr::null_mut();
    }
    let n = unsafe { CStr::from_ptr(name) }.to_string_lossy();
    let found = find_asset(&n);
    if std::env::var_os("RUVAI_TRACE_ASSETS").is_some() {
        eprintln!("[assets] open {n:?} → {}", found.as_ref().map(|a| format!("{} bytes", a.data.len())).unwrap_or_else(|| "not found".into()));
    }
    match found {
        Some(a) => Box::into_raw(Box::new(a)) as *mut c_void,
        None => std::ptr::null_mut(),
    }
}

unsafe fn asset<'a>(a: *mut c_void) -> &'a mut Asset {
    unsafe { &mut *(a as *mut Asset) }
}

extern "C" fn asset_get_length(a: *mut c_void) -> i64 {
    unsafe { asset(a) }.data.len() as i64
}

extern "C" fn asset_remaining(a: *mut c_void) -> i64 {
    let a = unsafe { asset(a) };
    (a.data.len() - a.pos) as i64
}

extern "C" fn asset_get_buffer(a: *mut c_void) -> *const c_void {
    unsafe { asset(a) }.data.as_ptr() as *const c_void
}

extern "C" fn asset_read(a: *mut c_void, buf: *mut c_void, count: usize) -> c_int {
    let a = unsafe { asset(a) };
    let n = count.min(a.data.len() - a.pos);
    unsafe { std::ptr::copy_nonoverlapping(a.data.as_ptr().add(a.pos), buf as *mut u8, n) };
    a.pos += n;
    n as c_int
}

extern "C" fn asset_seek(a: *mut c_void, off: i64, whence: c_int) -> i64 {
    let a = unsafe { asset(a) };
    let base = match whence {
        libc::SEEK_SET => 0,
        libc::SEEK_CUR => a.pos as i64,
        libc::SEEK_END => a.data.len() as i64,
        _ => return -1,
    };
    let p = base + off;
    if p < 0 || p > a.data.len() as i64 {
        return -1;
    }
    a.pos = p as usize;
    p
}

/// Android hands out the APK itself plus an offset for uncompressed assets.
/// We do the same, and fall back to an in-memory file for compressed ones
/// (where Android would fail; the engine copes with either).
extern "C" fn asset_open_fd(a: *mut c_void, start: *mut i64, len: *mut i64) -> c_int {
    let a = unsafe { asset(a) };
    let (fd, at) = match &a.stored {
        Some((apk, off)) => match std::fs::File::open(apk) {
            Ok(f) => (f.into_raw_fd(), *off as i64),
            Err(_) => return -1,
        },
        None => {
            let fd = unsafe { libc::memfd_create(c"ruvai-asset".as_ptr(), libc::MFD_CLOEXEC) };
            if fd < 0 {
                return -1;
            }
            let mut f = unsafe { <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd) };
            if f.write_all(&a.data).is_err() {
                return -1;
            }
            (f.into_raw_fd(), 0)
        }
    };
    unsafe {
        *start = at;
        *len = a.data.len() as i64;
    }
    fd
}

extern "C" fn asset_close(a: *mut c_void) {
    if !a.is_null() {
        drop(unsafe { Box::from_raw(a as *mut Asset) });
    }
}

// ── Configuration ───────────────────────────────────────────────────────────

/// Device configuration. Matches the JNI side's locale (en-US) and describes
/// a desktop: large screen, no navigation keys.
#[derive(Clone)]
pub struct Config {
    pub language: [u8; 2],
    pub country: [u8; 2],
    pub width_dp: i32,
    pub height_dp: i32,
}

impl Default for Config {
    fn default() -> Self {
        Config { language: *b"en", country: *b"US", width_dp: 1280, height_dp: 720 }
    }
}

fn config() -> &'static Mutex<Config> {
    static C: OnceLock<Mutex<Config>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// What new configurations report now.
pub fn current_config() -> Config {
    config().lock().unwrap().clone()
}

/// Change what new configurations report (e.g. the window size, in dp).
pub fn set_config(c: Config) {
    *config().lock().unwrap() = c;
}

const SCREENSIZE_XLARGE: i32 = 4;
const NAVHIDDEN_YES: i32 = 2;

extern "C" fn config_new() -> *mut c_void {
    Box::into_raw(Box::new(config().lock().unwrap().clone())) as *mut c_void
}

extern "C" fn config_delete(c: *mut c_void) {
    if !c.is_null() {
        drop(unsafe { Box::from_raw(c as *mut Config) });
    }
}

extern "C" fn config_from_asset_manager(c: *mut c_void, _mgr: *const c_void) {
    if !c.is_null() {
        unsafe { *(c as *mut Config) = config().lock().unwrap().clone() };
    }
}

unsafe fn cfg<'a>(c: *const c_void) -> &'a Config {
    unsafe { &*(c as *const Config) }
}

extern "C" fn config_language(c: *const c_void, out: *mut u8) {
    unsafe { std::ptr::copy_nonoverlapping(cfg(c).language.as_ptr(), out, 2) };
}

extern "C" fn config_country(c: *const c_void, out: *mut u8) {
    unsafe { std::ptr::copy_nonoverlapping(cfg(c).country.as_ptr(), out, 2) };
}

extern "C" fn config_nav_hidden(_c: *const c_void) -> i32 {
    NAVHIDDEN_YES
}

extern "C" fn config_screen_size(_c: *const c_void) -> i32 {
    SCREENSIZE_XLARGE
}

extern "C" fn config_width_dp(c: *const c_void) -> i32 {
    unsafe { cfg(c) }.width_dp
}

extern "C" fn config_height_dp(c: *const c_void) -> i32 {
    unsafe { cfg(c) }.height_dp
}

// ── Looper ──────────────────────────────────────────────────────────────────

const POLL_WAKE: c_int = -1;
const POLL_CALLBACK: c_int = -2;
const POLL_TIMEOUT: c_int = -3;
const POLL_ERROR: c_int = -4;
const EVENT_INPUT: c_int = 1;
const EVENT_OUTPUT: c_int = 2;
const EVENT_ERROR: c_int = 4;
const EVENT_HANGUP: c_int = 8;

type Callback = extern "C" fn(fd: c_int, events: c_int, data: *mut c_void) -> c_int;

struct Watch {
    ident: c_int,
    callback: Option<Callback>,
    data: *mut c_void,
}

struct Looper {
    epoll: c_int,
    wake: c_int,
    refs: Mutex<usize>,
    fds: Mutex<HashMap<c_int, Watch>>,
}
unsafe impl Send for Looper {}
unsafe impl Sync for Looper {}

thread_local! {
    static THREAD_LOOPER: RefCell<*const Looper> = const { RefCell::new(std::ptr::null()) };
}

fn to_epoll(ev: c_int) -> u32 {
    let mut e = 0;
    if ev & EVENT_INPUT != 0 {
        e |= libc::EPOLLIN as u32;
    }
    if ev & EVENT_OUTPUT != 0 {
        e |= libc::EPOLLOUT as u32;
    }
    e
}

fn from_epoll(e: u32) -> c_int {
    let mut ev = 0;
    if e & libc::EPOLLIN as u32 != 0 {
        ev |= EVENT_INPUT;
    }
    if e & libc::EPOLLOUT as u32 != 0 {
        ev |= EVENT_OUTPUT;
    }
    if e & libc::EPOLLERR as u32 != 0 {
        ev |= EVENT_ERROR;
    }
    if e & libc::EPOLLHUP as u32 != 0 {
        ev |= EVENT_HANGUP;
    }
    ev
}

fn new_looper() -> *const Looper {
    unsafe {
        let epoll = libc::epoll_create1(libc::EPOLL_CLOEXEC);
        let wake = libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC);
        let mut ev = libc::epoll_event { events: libc::EPOLLIN as u32, u64: wake as u64 };
        libc::epoll_ctl(epoll, libc::EPOLL_CTL_ADD, wake, &mut ev);
        Box::into_raw(Box::new(Looper { epoll, wake, refs: Mutex::new(1), fds: Mutex::new(HashMap::new()) }))
    }
}

extern "C" fn looper_prepare(_opts: c_int) -> *const c_void {
    THREAD_LOOPER.with(|l| {
        let mut l = l.borrow_mut();
        if l.is_null() {
            *l = new_looper();
        }
        *l as *const c_void
    })
}

extern "C" fn looper_for_thread() -> *const c_void {
    THREAD_LOOPER.with(|l| *l.borrow() as *const c_void)
}

unsafe fn looper<'a>(l: *const c_void) -> Option<&'a Looper> {
    unsafe { (l as *const Looper).as_ref() }
}

/// Give the calling thread a looper, as Android's UI thread always has.
pub fn prepare_main_looper() {
    looper_prepare(0);
}

/// Have the calling thread's looper wake when `fd` is readable (as an
/// ident fd: `poll_main` just returns).
pub fn watch_main_fd(fd: c_int) {
    const IDENT: c_int = 0x5255; // any positive ident
    looper_add_fd(looper_for_thread(), fd, IDENT, 1 /* ALOOPER_EVENT_INPUT */, None, std::ptr::null_mut());
}

/// Run the calling thread's looper once, like Android's UI thread does
/// between messages. Returns the ALooper poll result.
pub fn poll_main(timeout_ms: i32) -> i32 {
    looper_poll_once(timeout_ms, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut())
}

extern "C" fn looper_acquire(l: *const c_void) {
    if let Some(lp) = unsafe { looper(l) } {
        *lp.refs.lock().unwrap() += 1;
    }
}

/// Loopers live as long as their thread; the count is kept for parity, and
/// one whose count drops to zero is simply left alive (Android frees it,
/// but no caller may use it afterwards either way).
extern "C" fn looper_release(l: *const c_void) {
    if let Some(lp) = unsafe { looper(l) } {
        let mut r = lp.refs.lock().unwrap();
        *r = r.saturating_sub(1);
    }
}

extern "C" fn looper_add_fd(l: *const c_void, fd: c_int, ident: c_int, events: c_int, callback: Option<Callback>, data: *mut c_void) -> c_int {
    let Some(lp) = (unsafe { looper(l) }) else { return -1 };
    let ident = if callback.is_some() { POLL_CALLBACK } else { ident };
    let mut ev = libc::epoll_event { events: to_epoll(events), u64: fd as u64 };
    let mut fds = lp.fds.lock().unwrap();
    let op = if fds.contains_key(&fd) { libc::EPOLL_CTL_MOD } else { libc::EPOLL_CTL_ADD };
    if unsafe { libc::epoll_ctl(lp.epoll, op, fd, &mut ev) } != 0 {
        return -1;
    }
    fds.insert(fd, Watch { ident, callback, data });
    1
}

extern "C" fn looper_remove_fd(l: *const c_void, fd: c_int) -> c_int {
    let Some(lp) = (unsafe { looper(l) }) else { return -1 };
    if lp.fds.lock().unwrap().remove(&fd).is_none() {
        return 0;
    }
    unsafe { libc::epoll_ctl(lp.epoll, libc::EPOLL_CTL_DEL, fd, std::ptr::null_mut()) };
    1
}

extern "C" fn looper_wake(l: *const c_void) {
    let one: u64 = 1;
    if let Some(lp) = unsafe { looper(l) } {
        unsafe { libc::write(lp.wake, &one as *const u64 as *const c_void, 8) };
    }
}

/// How long a zero-timeout poll waits when nothing is ready.
const IDLE_POLL_NS: i64 = 200_000;

/// A zero-timeout poll. The engine's main loop polls with timeout 0 while
/// it's drawing and runs a frame tick after every empty poll, which on its
/// own spins a whole core (~500,000 polls a second for ~75 frames). An
/// empty poll here waits up to 0.2 ms instead: an fd that becomes ready
/// still ends it at once, and 5,000 ticks a second is far more than any
/// frame rate needs.
fn idle_poll(epoll: c_int, evs: &mut [libc::epoll_event]) -> c_int {
    let n = unsafe { libc::epoll_wait(epoll, evs.as_mut_ptr(), evs.len() as c_int, 0) };
    if n != 0 {
        return n;
    }
    // epoll_pwait2 takes a timespec, so the wait can be under 1 ms.
    let ts = libc::timespec { tv_sec: 0, tv_nsec: IDLE_POLL_NS };
    let r = unsafe { libc::syscall(libc::SYS_epoll_pwait2, epoll, evs.as_mut_ptr(), evs.len() as c_int, &ts as *const libc::timespec, std::ptr::null::<libc::sigset_t>(), 0usize) };
    if r < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOSYS) {
        // Kernels before 5.11: no sub-millisecond wait, so keep the engine's pace.
        return 0;
    }
    r as c_int
}

/// One wait. Callbacks run here; the first fd without a callback is returned
/// to the caller by its ident, as Android does.
extern "C" fn looper_poll_once(timeout_ms: c_int, out_fd: *mut c_int, out_events: *mut c_int, out_data: *mut *mut c_void) -> c_int {
    let l = looper_for_thread();
    let Some(lp) = (unsafe { looper(l) }) else { return POLL_ERROR };
    let mut evs = [libc::epoll_event { events: 0, u64: 0 }; 16];
    let n = if timeout_ms == 0 {
        idle_poll(lp.epoll, &mut evs)
    } else {
        unsafe { libc::epoll_wait(lp.epoll, evs.as_mut_ptr(), evs.len() as c_int, timeout_ms) }
    };
    if n < 0 {
        return if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) { POLL_WAKE } else { POLL_ERROR };
    }
    if n == 0 {
        return POLL_TIMEOUT;
    }
    let mut result = POLL_WAKE;
    for e in &evs[..n as usize] {
        let fd = e.u64 as c_int;
        let events = from_epoll(e.events);
        if fd == lp.wake {
            let mut v: u64 = 0;
            unsafe { libc::read(lp.wake, &mut v as *mut u64 as *mut c_void, 8) };
            continue;
        }
        let (ident, callback, data) = match lp.fds.lock().unwrap().get(&fd) {
            Some(w) => (w.ident, w.callback, w.data),
            None => continue,
        };
        match callback {
            Some(cb) => {
                if cb(fd, events, data) == 0 {
                    looper_remove_fd(l, fd);
                }
                if result == POLL_WAKE {
                    result = POLL_CALLBACK;
                }
            }
            None if result < 0 => {
                unsafe {
                    if !out_fd.is_null() {
                        *out_fd = fd;
                    }
                    if !out_events.is_null() {
                        *out_events = events;
                    }
                    if !out_data.is_null() {
                        *out_data = data;
                    }
                }
                result = ident;
            }
            None => {}
        }
    }
    result
}

extern "C" fn looper_poll_all(timeout_ms: c_int, out_fd: *mut c_int, out_events: *mut c_int, out_data: *mut *mut c_void) -> c_int {
    loop {
        let r = looper_poll_once(timeout_ms, out_fd, out_events, out_data);
        if r != POLL_CALLBACK {
            return r;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_reports_desktop_en_us() {
        let c = config_new();
        let (mut lang, mut country) = ([0u8; 2], [0u8; 2]);
        config_language(c, lang.as_mut_ptr());
        config_country(c, country.as_mut_ptr());
        assert_eq!((&lang, &country), (b"en", b"US"));
        assert_eq!(config_screen_size(c), SCREENSIZE_XLARGE);
        assert!(config_width_dp(c) > 0 && config_height_dp(c) > 0);
        config_delete(c);
    }

    #[test]
    fn assets_come_from_the_apk() {
        let dir = std::env::temp_dir().join(format!("ruvai-assets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let apk = dir.join("t.apk");
        let mut w = zip::ZipWriter::new(std::fs::File::create(&apk).unwrap());
        let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let deflated = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        w.start_file("assets/plain.txt", stored).unwrap();
        w.write_all(b"hello assets").unwrap();
        w.start_file("assets/dir/packed.txt", deflated).unwrap();
        w.write_all(&b"x".repeat(4096)).unwrap();
        w.finish().unwrap();
        set_apks(&[apk.clone()]);

        assert!(asset_manager_open(std::ptr::null(), c"missing".as_ptr(), 0).is_null());
        let a = asset_manager_open(std::ptr::null(), c"plain.txt".as_ptr(), 0);
        assert_eq!(asset_get_length(a), 12);
        let mut buf = [0u8; 5];
        assert_eq!(asset_read(a, buf.as_mut_ptr() as *mut c_void, 5), 5);
        assert_eq!(&buf, b"hello");
        assert_eq!(asset_remaining(a), 7);
        // Uncompressed: the fd is the APK, at an offset.
        let (mut start, mut len) = (0i64, 0i64);
        let fd = asset_open_fd(a, &mut start, &mut len);
        assert!(fd >= 0 && start > 0 && len == 12);
        let mut got = [0u8; 12];
        unsafe { libc::pread(fd, got.as_mut_ptr() as *mut c_void, 12, start) };
        assert_eq!(&got, b"hello assets");
        unsafe { libc::close(fd) };
        asset_close(a);

        let b = asset_manager_open(std::ptr::null(), c"dir/packed.txt".as_ptr(), 0);
        assert_eq!(asset_get_length(b), 4096);
        let fd = asset_open_fd(b, &mut start, &mut len);
        assert!(fd >= 0 && start == 0 && len == 4096);
        unsafe { libc::close(fd) };
        asset_close(b);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn looper_wakes_and_dispatches() {
        extern "C" fn cb(fd: c_int, events: c_int, data: *mut c_void) -> c_int {
            let mut v = 0u64;
            unsafe { libc::read(fd, &mut v as *mut u64 as *mut c_void, 8) };
            assert_eq!(events & EVENT_INPUT, EVENT_INPUT);
            unsafe { *(data as *mut u64) += v };
            1
        }
        std::thread::spawn(|| {
            assert!(looper_for_thread().is_null());
            let l = looper_prepare(0);
            assert_eq!(l, looper_prepare(0));
            assert_eq!(looper_poll_once(0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()), POLL_TIMEOUT);
            looper_wake(l);
            assert_eq!(looper_poll_once(100, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()), POLL_WAKE);

            let mut seen = 0u64;
            let efd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK) };
            assert_eq!(looper_add_fd(l, efd, 0, EVENT_INPUT, Some(cb), &mut seen as *mut u64 as *mut c_void), 1);
            unsafe { libc::write(efd, &5u64 as *const u64 as *const c_void, 8) };
            assert_eq!(looper_poll_once(100, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()), POLL_CALLBACK);
            assert_eq!(seen, 5);
            assert_eq!(looper_remove_fd(l, efd), 1);

            // Without a callback, the fd comes back by its ident.
            looper_add_fd(l, efd, 7, EVENT_INPUT, None, std::ptr::null_mut());
            unsafe { libc::write(efd, &1u64 as *const u64 as *const c_void, 8) };
            let mut fd = -1;
            assert_eq!(looper_poll_once(100, &mut fd, std::ptr::null_mut(), std::ptr::null_mut()), 7);
            assert_eq!(fd, efd);
            unsafe { libc::close(efd) };
        })
        .join()
        .unwrap();
    }
}
