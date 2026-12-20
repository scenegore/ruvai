//! Milestone 2: Android's C library (bionic) on top of glibc.
//!
//! [`resolve`] answers the loader's question "what address is this import?":
//!
//! 1. Functions whose Android version differs from glibc's (layout, numbering
//!    or Android-only) go to adapters in [`crate::shim`].
//! 2. The dynamic-linker API (`dlopen`, `dlsym`, `dladdr`,
//!    `dl_iterate_phdr`…) is implemented here, so the engine can find our
//!    loaded libraries and C++ exceptions can unwind through them.
//! 3. Exports of libraries we loaded.
//! 4. Everything else passes through to the host's glibc, libm, EGL and
//!    GLES by name (same ABI on x86_64 for these).
//!
//! Anything still unknown becomes a labelled stub (see [`crate::loader`]).

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::{Mutex, OnceLock};

use crate::shim::*;

/// Bionic's stack-protector guard (data import). Any fixed random value works
/// as long as it never changes while the library runs.
static mut STACK_CHK_GUARD: u64 = 0;

/// Adapters for functions whose bionic version differs from glibc's.
fn overrides() -> &'static HashMap<&'static str, u64> {
    static MAP: OnceLock<HashMap<&'static str, u64>> = OnceLock::new();
    MAP.get_or_init(|| {
        let f = |p: *const ()| p as u64;
        let mut m: HashMap<&'static str, u64> = HashMap::new();
        m.insert("__android_log_write", f(ruvai___android_log_write as *const ()));
        m.insert("__android_log_buf_write", f(ruvai___android_log_buf_write as *const ()));
        m.insert("__android_log_print", f(ruvai___android_log_print as *const ()));
        m.insert("__android_log_assert", f(ruvai___android_log_assert as *const ()));
        m.insert("android_set_abort_message", f(ruvai_android_set_abort_message as *const ()));
        m.insert("__errno", f(ruvai___errno as *const ()));
        m.insert("__system_property_get", f(ruvai___system_property_get as *const ()));
        m.insert("__strlen_chk", f(ruvai___strlen_chk as *const ()));
        m.insert("__strchr_chk", f(ruvai___strchr_chk as *const ()));
        m.insert("__strncpy_chk2", f(ruvai___strncpy_chk2 as *const ()));
        m.insert("__write_chk", f(ruvai___write_chk as *const ()));
        m.insert("__sendto_chk", f(ruvai___sendto_chk as *const ()));
        m.insert("__FD_SET_chk", f(ruvai___FD_SET_chk as *const ()));
        m.insert("__FD_CLR_chk", f(ruvai___FD_CLR_chk as *const ()));
        m.insert("__FD_ISSET_chk", f(ruvai___FD_ISSET_chk as *const ()));
        m.insert("strerror_r", f(ruvai_strerror_r as *const ()));
        m.insert("__gnu_strerror_r", f(ruvai___gnu_strerror_r as *const ()));
        m.insert("__gcov_dump", f(ruvai___gcov_noop as *const ()));
        m.insert("__gcov_flush", f(ruvai___gcov_noop as *const ()));
        m.insert("sysconf", f(ruvai_sysconf as *const ()));
        m.insert("sigemptyset", f(ruvai_sigemptyset as *const ()));
        m.insert("sigfillset", f(ruvai_sigfillset as *const ()));
        m.insert("pthread_sigmask", f(ruvai_pthread_sigmask as *const ()));
        m.insert("sigprocmask", f(ruvai_pthread_sigmask as *const ()));
        m.insert("sigaction", f(ruvai_sigaction as *const ()));
        m.insert("getaddrinfo", f(ruvai_getaddrinfo as *const ()));
        m.insert("freeaddrinfo", f(ruvai_freeaddrinfo as *const ()));
        m.insert("sem_init", f(ruvai_sem_init as *const ()));
        m.insert("sem_destroy", f(ruvai_sem_destroy as *const ()));
        m.insert("sem_wait", f(ruvai_sem_wait as *const ()));
        m.insert("sem_post", f(ruvai_sem_post as *const ()));
        m.insert("setjmp", f(ruvai_setjmp as *const ()));
        m.insert("_setjmp", f(ruvai_setjmp as *const ()));
        m.insert("longjmp", f(ruvai_longjmp as *const ()));
        m.insert("_longjmp", f(ruvai_longjmp as *const ()));
        m.insert("fflush", f(ruvai_fflush as *const ()));
        m.insert("vfprintf", f(ruvai_vfprintf as *const ()));
        m.insert("fprintf", f(ruvai_fprintf as *const ()));
        m.insert("fscanf", f(ruvai_fscanf as *const ()));
        m.insert("fputs", f(ruvai_fputs as *const ()));
        m.insert("fwrite", f(ruvai_fwrite as *const ()));
        m.insert("fputc", f(ruvai_fputc as *const ()));
        m.insert("fclose", f(ruvai_fclose as *const ()));
        m.insert("fileno", f(ruvai_fileno as *const ()));
        m.insert("setvbuf", f(ruvai_setvbuf as *const ()));
        m.insert("fgets", f(ruvai_fgets as *const ()));
        m.insert("fgetc", f(ruvai_fgetc as *const ()));
        m.insert("getc", f(ruvai_getc as *const ()));
        m.insert("fread", f(ruvai_fread as *const ()));
        m.insert("fseek", f(ruvai_fseek as *const ()));
        m.insert("fseeko", f(ruvai_fseeko as *const ()));
        m.insert("ftell", f(ruvai_ftell as *const ()));
        m.insert("ftello", f(ruvai_ftello as *const ()));
        m.insert("feof", f(ruvai_feof as *const ()));
        m.insert("ferror", f(ruvai_ferror as *const ()));
        m.insert("clearerr", f(ruvai_clearerr as *const ()));
        m.insert("ungetc", f(ruvai_ungetc as *const ()));
        m.insert("fputwc", f(ruvai_fputwc as *const ()));
        m.insert("__fwrite_chk", f(ruvai___fwrite_chk2 as *const ()));
        m.insert("__sF", std::ptr::addr_of!(ruvai___sF) as u64);
        m.insert("dlopen", f(dlopen as *const ()));
        m.insert("dlsym", f(dlsym as *const ()));
        m.insert("dlclose", f(dlclose as *const ()));
        m.insert("dlerror", f(dlerror as *const ()));
        m.insert("dladdr", f(dladdr as *const ()));
        m.insert("dl_iterate_phdr", f(dl_iterate_phdr as *const ()));
        m.extend(crate::android::symbols());
        m.extend(crate::window::symbols().iter().map(|(k, v)| (*k, *v)));
        m.extend(crate::vulkan::symbols().iter().map(|(k, v)| (*k, *v)));
        unsafe {
            let mut g = 0u64;
            libc::getrandom(&mut g as *mut u64 as *mut c_void, 8, 0);
            STACK_CHK_GUARD = g & !0xff; // low byte 0, like the real guard
            m.insert("__stack_chk_guard", std::ptr::addr_of!(STACK_CHK_GUARD) as u64);
        }
        m
    })
}

/// Optional hooks the engine checks for null before calling (weak imports).
const NULL_OK: &[&str] = &["ZSTD_trace_compress_begin", "ZSTD_trace_compress_end", "ZSTD_trace_decompress_begin", "ZSTD_trace_decompress_end"];

/// Host libraries Android names map to.
const HOST_LIBS: &[(&str, &str)] = &[("libc.so", "libc.so.6"), ("libm.so", "libm.so.6"), ("libEGL.so", "libEGL.so.1"), ("libGLESv2.so", "libGLESv2.so.2"), ("libGLESv3.so", "libGLESv2.so.2"), ("libvulkan.so", "libvulkan.so.1"), ("libvulkan.so.1", "libvulkan.so.1")];

struct Host(*mut c_void);
unsafe impl Send for Host {}
unsafe impl Sync for Host {}

fn host_handles() -> &'static Vec<Host> {
    static H: OnceLock<Vec<Host>> = OnceLock::new();
    H.get_or_init(|| {
        ["libc.so.6", "libm.so.6", "libEGL.so.1", "libGLESv2.so.2"]
            .iter()
            .map(|n| {
                let c = CString::new(*n).unwrap();
                Host(unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) })
            })
            .filter(|h| !h.0.is_null())
            .collect()
    })
}

// ── Our loaded libraries (for dlopen/dlsym/dladdr/dl_iterate_phdr) ──────────

#[derive(Clone)]
pub struct Loaded {
    pub name: CString,
    pub base: u64,
    pub span: u64,
    pub phdr: u64,
    pub phnum: u16,
    pub exports: HashMap<String, u64>,
}

fn loaded() -> &'static Mutex<Vec<Loaded>> {
    static L: OnceLock<Mutex<Vec<Loaded>>> = OnceLock::new();
    L.get_or_init(Default::default)
}

/// Make a loaded library visible to the engine's dynamic-linker calls.
pub fn register(lib: Loaded) {
    loaded().lock().unwrap().push(lib);
}

/// Where an address falls: (library name, offset), for crash reports.
pub fn locate(addr: u64) -> Option<(String, u64)> {
    let l = loaded().try_lock().ok()?;
    l.iter().find(|x| addr >= x.base && addr < x.base + x.span).map(|x| (x.name.to_string_lossy().into_owned(), addr - x.base))
}

/// The resolver for [`crate::loader::Library::load`].
pub fn resolve(name: &str) -> Option<u64> {
    if let Some(a) = overrides().get(name) {
        return Some(*a);
    }
    if NULL_OK.contains(&name) {
        return Some(0);
    }
    if let Some(a) = loaded().lock().unwrap().iter().find_map(|l| l.exports.get(name).copied()) {
        return Some(a);
    }
    let c = CString::new(name).ok()?;
    host_handles().iter().map(|h| unsafe { libc::dlsym(h.0, c.as_ptr()) }).find(|p| !p.is_null()).map(|p| p as u64)
}

// ── Dynamic linker API ──────────────────────────────────────────────────────

/// Handles we give out: the "Android system" (resolves via [`resolve`]),
/// a host library, or one of our loaded libraries.
#[derive(Clone, Copy)]
enum Handle {
    System,
    Host(usize),
    Ours(usize),
}

struct State {
    handles: Vec<(Handle, Box<u8>)>,
    hosts: Vec<Host>,
    error: Option<CString>,
}
unsafe impl Send for State {}

fn dl() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(State { handles: vec![], hosts: vec![], error: None }))
}

fn handle_ptr(st: &mut State, h: Handle) -> *mut c_void {
    let b = Box::new(0u8);
    let p = &*b as *const u8 as *mut c_void;
    st.handles.push((h, b));
    p
}

fn lookup(st: &State, p: *mut c_void) -> Option<Handle> {
    st.handles.iter().find(|(_, b)| &**b as *const u8 as *mut c_void == p).map(|(h, _)| *h)
}

extern "C" fn dlopen(name: *const c_char, _flags: c_int) -> *mut c_void {
    let mut st = dl().lock().unwrap();
    if name.is_null() {
        return handle_ptr(&mut st, Handle::System);
    }
    let full = unsafe { CStr::from_ptr(name) }.to_string_lossy().into_owned();
    let base = full.rsplit('/').next().unwrap_or(&full).to_string();
    if let Some(i) = loaded().lock().unwrap().iter().position(|l| l.name.to_string_lossy() == base) {
        return handle_ptr(&mut st, Handle::Ours(i));
    }
    // RUVAI_DROID_GLES=1 hides Vulkan so the engine draws with GLES.
    if base.starts_with("libvulkan.so") && std::env::var_os("RUVAI_DROID_GLES").is_some() {
        st.error = CString::new("dlopen failed: libvulkan.so hidden (RUVAI_DROID_GLES)").ok();
        return std::ptr::null_mut();
    }
    if let Some((_, host)) = HOST_LIBS.iter().find(|(a, _)| *a == base) {
        let c = CString::new(*host).unwrap();
        let h = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if !h.is_null() {
            st.hosts.push(Host(h));
            let i = st.hosts.len() - 1;
            return handle_ptr(&mut st, Handle::Host(i));
        }
    }
    // Other Android system libraries resolve through the shim.
    if ["liblog.so", "libdl.so", "libandroid.so", "libOpenSLES.so", "libmediandk.so", "libOpenMAXAL.so", "libjnigraphics.so"].contains(&base.as_str()) {
        return handle_ptr(&mut st, Handle::System);
    }
    eprintln!("[W/ruvai-droid] dlopen({full}): not available");
    st.error = CString::new(format!("dlopen failed: library \"{full}\" not found")).ok();
    std::ptr::null_mut()
}

extern "C" fn dlsym(handle: *mut c_void, sym: *const c_char) -> *mut c_void {
    let name = unsafe { CStr::from_ptr(sym) }.to_string_lossy().into_owned();
    let mut st = dl().lock().unwrap();
    // RTLD_DEFAULT (0) / RTLD_NEXT (-1) search everything.
    let h = if handle.is_null() || handle as isize == -1 { Some(Handle::System) } else { lookup(&st, handle) };
    let found = match h {
        // Our overrides win even when asked of the host library itself
        // (the engine may dlsym EGL calls from its own libEGL handle).
        Some(Handle::Host(_)) if overrides().contains_key(name.as_str()) => overrides().get(name.as_str()).copied(),
        Some(Handle::Host(i)) => {
            let c = CString::new(name.clone()).unwrap();
            let p = unsafe { libc::dlsym(st.hosts[i].0, c.as_ptr()) };
            (!p.is_null()).then_some(p as u64)
        }
        Some(Handle::Ours(i)) => loaded().lock().unwrap().get(i).and_then(|l| l.exports.get(&name).copied()),
        Some(Handle::System) => {
            drop(st);
            let r = resolve(&name).filter(|a| *a != 0);
            st = dl().lock().unwrap();
            r
        }
        None => None,
    };
    match found {
        Some(a) => a as *mut c_void,
        None => {
            st.error = CString::new(format!("undefined symbol: {name}")).ok();
            std::ptr::null_mut()
        }
    }
}

extern "C" fn dlclose(_h: *mut c_void) -> c_int {
    0
}

extern "C" fn dlerror() -> *const c_char {
    // The string must outlive the call; keep the last one around.
    static LAST: Mutex<Option<CString>> = Mutex::new(None);
    let e = dl().lock().unwrap().error.take();
    let mut last = LAST.lock().unwrap();
    *last = e;
    last.as_ref().map(|c| c.as_ptr()).unwrap_or(std::ptr::null())
}

extern "C" fn dladdr(addr: *const c_void, info: *mut libc::Dl_info) -> c_int {
    let a = addr as u64;
    if let Some(l) = loaded().lock().unwrap().iter().find(|l| a >= l.base && a < l.base + l.span) {
        // Nearest export at or below the address, if any.
        let best = l.exports.iter().filter(|(_, v)| **v <= a).max_by_key(|(_, v)| **v);
        unsafe {
            (*info).dli_fname = l.name.as_ptr();
            (*info).dli_fbase = l.base as *mut c_void;
            (*info).dli_sname = std::ptr::null();
            (*info).dli_saddr = best.map(|(_, v)| *v as *mut c_void).unwrap_or(std::ptr::null_mut());
        }
        return 1;
    }
    unsafe { libc::dladdr(addr, info) }
}

type IterCb = unsafe extern "C" fn(*mut libc::dl_phdr_info, usize, *mut c_void) -> c_int;

extern "C" fn dl_iterate_phdr(cb: Option<IterCb>, data: *mut c_void) -> c_int {
    let Some(cb) = cb else { return 0 };
    let libs = loaded().lock().unwrap().clone();
    for l in &libs {
        let mut info: libc::dl_phdr_info = unsafe { std::mem::zeroed() };
        info.dlpi_addr = l.base;
        info.dlpi_name = l.name.as_ptr();
        info.dlpi_phdr = l.phdr as *const libc::Elf64_Phdr;
        info.dlpi_phnum = l.phnum;
        let r = unsafe { cb(&mut info, std::mem::size_of::<libc::dl_phdr_info>(), data) };
        if r != 0 {
            return r;
        }
    }
    unsafe { libc::dl_iterate_phdr(Some(cb), data) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapters_resolve() {
        for n in ["__errno", "sigaction", "setjmp", "dlopen", "__android_log_print", "__stack_chk_guard"] {
            assert!(resolve(n).is_some_and(|a| a != 0), "{n}");
        }
        assert_eq!(resolve("ZSTD_trace_compress_begin"), Some(0));
        assert!(resolve("malloc").is_some(), "passthrough to glibc");
        assert!(resolve("definitely_not_a_function_xyz").is_none());
    }

    #[test]
    fn sysconf_maps_bionic_numbers() {
        let f: extern "C" fn(c_int) -> libc::c_long = unsafe { std::mem::transmute(resolve("sysconf").unwrap() as usize) };
        assert_eq!(f(0x27), unsafe { libc::sysconf(libc::_SC_PAGESIZE) });
        assert_eq!(f(0x61), unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) });
    }

    #[test]
    fn signal_sets_are_8_bytes() {
        // A bionic sigset_t is one u64; glibc would write 128 bytes here.
        let mut guard = [0xAAu64; 3];
        let fill: extern "C" fn(*mut u64) -> c_int = unsafe { std::mem::transmute(resolve("sigfillset").unwrap() as usize) };
        fill(&mut guard[1]);
        assert_eq!(guard, [0xAA, u64::MAX, 0xAA]);
        let mask: extern "C" fn(c_int, *const u64, *mut u64) -> c_int = unsafe { std::mem::transmute(resolve("pthread_sigmask").unwrap() as usize) };
        let mut old = [0xAAu64; 3];
        assert_eq!(mask(libc::SIG_BLOCK, std::ptr::null(), &mut old[1]), 0);
        assert_eq!((old[0], old[2]), (0xAA, 0xAA));
    }

    #[test]
    fn setjmp_longjmp_fit_bionic_buffer() {
        type SetJmp = unsafe extern "C" fn(*mut u64) -> c_int;
        type LongJmp = unsafe extern "C" fn(*mut u64, c_int) -> !;
        let sj: SetJmp = unsafe { std::mem::transmute(resolve("setjmp").unwrap() as usize) };
        let lj: LongJmp = unsafe { std::mem::transmute(resolve("longjmp").unwrap() as usize) };
        // 11 longs (bionic) plus a guard word that must stay untouched.
        let mut buf = [0u64; 12];
        buf[11] = 0x5555;
        static HITS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let r = unsafe { sj(buf.as_mut_ptr()) };
        HITS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if r == 0 {
            unsafe { lj(buf.as_mut_ptr(), 7) };
        }
        assert_eq!(r, 7);
        assert_eq!(HITS.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(buf[11], 0x5555);
    }

    #[test]
    fn property_and_errno() {
        let get: extern "C" fn(*const c_char, *mut c_char) -> c_int = unsafe { std::mem::transmute(resolve("__system_property_get").unwrap() as usize) };
        let mut v = [0 as c_char; 92];
        let n = get(c"ro.build.version.sdk".as_ptr(), v.as_mut_ptr());
        assert_eq!(n, 2);
        assert_eq!(unsafe { CStr::from_ptr(v.as_ptr()) }.to_str().unwrap(), "34");
        let errno: extern "C" fn() -> *mut c_int = unsafe { std::mem::transmute(resolve("__errno").unwrap() as usize) };
        unsafe { *libc::__errno_location() = 42 };
        assert_eq!(unsafe { *errno() }, 42);
    }
}
