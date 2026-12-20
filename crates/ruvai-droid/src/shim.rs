//! The parts of Android's C library (bionic) that can't simply be passed
//! through to glibc, because the function is Android-only, variadic, or uses
//! a struct whose layout differs between the two; and the variadic JNI
//! entries. Layout notes are for x86_64 (LP64).
//!
//! Every function here is exported as `ruvai_<bionic name>`, and
//! [`crate::bionic`] maps the bionic name to it.
//!
//! C variadic functions can't be defined in stable Rust, so each variadic
//! entry is a small naked trampoline ([`va_entry!`], [`jni_entry!`]): it
//! saves the argument registers, builds a System V `va_list` over them and
//! the caller's stack, and calls an ordinary function that takes the
//! `va_list` (glibc's `v…` functions, or the JNI `…V` form).

#![allow(non_upper_case_globals, clippy::missing_safety_doc)]

use libc::{FILE, addrinfo, c_char, c_int, c_long, c_uint, c_void, off_t, size_t, sockaddr, socklen_t, ssize_t};
use std::ptr::null_mut;

/// A `va_list` as glibc takes it (on x86_64 a pointer to `__va_list_tag`).
pub type VaList = *mut c_void;

unsafe extern "C" {
    static stdin: *mut FILE;
    static stdout: *mut FILE;
    static stderr: *mut FILE;
    fn vsnprintf(buf: *mut c_char, n: size_t, fmt: *const c_char, ap: VaList) -> c_int;
    fn vfprintf(f: *mut FILE, fmt: *const c_char, ap: VaList) -> c_int;
    fn vfscanf(f: *mut FILE, fmt: *const c_char, ap: VaList) -> c_int;
    fn __xpg_strerror_r(e: c_int, buf: *mut c_char, n: size_t) -> c_int;
    fn __errno_location() -> *mut c_int;
    fn fputwc(c: c_uint, f: *mut FILE) -> c_uint;
    fn getc(f: *mut FILE) -> c_int;
}

// ── Variadic trampolines ────────────────────────────────────────────────────

/// `$name(fixed…, ...)` → `$target(fixed…, va_list)`. `$fixed` is the
/// number of named integer arguments; `$va_reg` the register the next
/// argument goes in (rdx for 2, rcx for 3).
///
/// Frame: 48 bytes of rdi…r9 and 128 of xmm0…7 (the register save area),
/// then the 24-byte `va_list` at +176. rsp stays 16-byte aligned.
macro_rules! va_entry {
    ($name:ident, $fixed:literal, $va_reg:literal, $target:path) => {
        #[unsafe(naked)]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name() {
            core::arch::naked_asm!(
                "push rbp",
                "mov rbp, rsp",
                "sub rsp, 208",
                "mov [rsp], rdi",
                "mov [rsp + 8], rsi",
                "mov [rsp + 16], rdx",
                "mov [rsp + 24], rcx",
                "mov [rsp + 32], r8",
                "mov [rsp + 40], r9",
                "movaps [rsp + 48], xmm0",
                "movaps [rsp + 64], xmm1",
                "movaps [rsp + 80], xmm2",
                "movaps [rsp + 96], xmm3",
                "movaps [rsp + 112], xmm4",
                "movaps [rsp + 128], xmm5",
                "movaps [rsp + 144], xmm6",
                "movaps [rsp + 160], xmm7",
                "mov dword ptr [rsp + 176], {gp}",
                "mov dword ptr [rsp + 180], 48",
                "lea rax, [rbp + 16]",
                "mov [rsp + 184], rax",
                "mov [rsp + 192], rsp",
                concat!("lea ", $va_reg, ", [rsp + 176]"),
                "call {target}",
                "leave",
                "ret",
                gp = const $fixed * 8,
                target = sym $target,
            )
        }
    };
}

/// A variadic JNI entry: `(env, a, b[, c], ...)` → slot `$slot` of the
/// JNIEnv table (the `…V` form, right after it), with the `va_list`.
macro_rules! jni_entry {
    ($name:ident, $fixed:literal, $va_reg:literal, $slot:literal) => {
        #[unsafe(naked)]
        unsafe extern "C" fn $name() {
            core::arch::naked_asm!(
                "push rbp",
                "mov rbp, rsp",
                "sub rsp, 208",
                "mov [rsp], rdi",
                "mov [rsp + 8], rsi",
                "mov [rsp + 16], rdx",
                "mov [rsp + 24], rcx",
                "mov [rsp + 32], r8",
                "mov [rsp + 40], r9",
                "movaps [rsp + 48], xmm0",
                "movaps [rsp + 64], xmm1",
                "movaps [rsp + 80], xmm2",
                "movaps [rsp + 96], xmm3",
                "movaps [rsp + 112], xmm4",
                "movaps [rsp + 128], xmm5",
                "movaps [rsp + 144], xmm6",
                "movaps [rsp + 160], xmm7",
                "mov dword ptr [rsp + 176], {gp}",
                "mov dword ptr [rsp + 180], 48",
                "lea rax, [rbp + 16]",
                "mov [rsp + 184], rax",
                "mov [rsp + 192], rsp",
                concat!("lea ", $va_reg, ", [rsp + 176]"),
                "mov rax, [rdi]",
                "call qword ptr [rax + {off}]",
                "leave",
                "ret",
                gp = const $fixed * 8,
                off = const $slot * 8,
            )
        }
    };
}

// ── Logging (liblog) ────────────────────────────────────────────────────────

fn quiet() -> bool {
    static Q: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *Q.get_or_init(|| std::env::var_os("RUVAI_DROID_QUIET").is_some())
}

unsafe fn cstr<'a>(p: *const c_char) -> std::borrow::Cow<'a, str> {
    if p.is_null() { "".into() } else { unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy() }
}

fn eprint_line(s: &str) {
    use std::io::Write;
    let _ = std::io::stderr().lock().write_all(s.as_bytes());
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai___android_log_write(prio: c_int, tag: *const c_char, msg: *const c_char) -> c_int {
    const NAMES: [&str; 9] = ["?", "?", "V", "D", "I", "W", "E", "F", "S"];
    if !quiet() || prio >= 6 {
        let p = NAMES.get(prio as usize).copied().unwrap_or("?");
        eprint_line(&format!("[{p}/{}] {}\n", unsafe { cstr(tag) }, unsafe { cstr(msg) }));
    }
    1
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai___android_log_buf_write(_buf: c_int, prio: c_int, tag: *const c_char, msg: *const c_char) -> c_int {
    unsafe { ruvai___android_log_write(prio, tag, msg) }
}

unsafe fn format_va(fmt: *const c_char, ap: VaList) -> [c_char; 2048] {
    let mut line = [0 as c_char; 2048];
    if !fmt.is_null() {
        unsafe { vsnprintf(line.as_mut_ptr(), line.len(), fmt, ap) };
    }
    line
}

extern "C" fn log_print_v(prio: c_int, tag: *const c_char, fmt: *const c_char, ap: VaList) -> c_int {
    let line = unsafe { format_va(fmt, ap) };
    unsafe { ruvai___android_log_write(prio, tag, line.as_ptr()) }
}

extern "C" fn log_assert_v(cond: *const c_char, tag: *const c_char, fmt: *const c_char, ap: VaList) {
    let line = unsafe { format_va(fmt, ap) };
    eprint_line(&format!("[F/{}] assertion {}: {}\n", unsafe { cstr(tag) }, unsafe { cstr(cond) }, unsafe { cstr(line.as_ptr()) }));
    std::process::abort();
}

va_entry!(ruvai___android_log_print, 3, "rcx", log_print_v);
va_entry!(ruvai___android_log_assert, 3, "rcx", log_assert_v);

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_android_set_abort_message(msg: *const c_char) {
    eprint_line(&format!("[F/abort] {}\n", unsafe { cstr(msg) }));
}

// ── errno, properties ───────────────────────────────────────────────────────

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai___errno() -> *mut c_int {
    unsafe { __errno_location() }
}

/// What a plain x86_64 Android 14 device reports. Unknown keys read as "".
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai___system_property_get(name: *const c_char, value: *mut c_char) -> c_int {
    const PROPS: [(&str, &str); 9] = [
        ("ro.build.version.sdk", "34"),
        ("ro.build.version.release", "14"),
        ("ro.product.cpu.abi", "x86_64"),
        ("ro.product.model", "Ruvai"),
        ("ro.product.manufacturer", "Ruvai"),
        ("ro.product.brand", "Ruvai"),
        ("ro.product.device", "ruvai"),
        ("ro.hardware", "ruvai"),
        ("ro.debuggable", "0"),
    ];
    let name = unsafe { cstr(name) };
    let v = PROPS.iter().find(|(k, _)| *k == name).map_or("", |(_, v)| v);
    unsafe {
        std::ptr::copy_nonoverlapping(v.as_ptr() as *const c_char, value, v.len());
        *value.add(v.len()) = 0;
    }
    v.len() as c_int
}

// ── Fortify (_chk) variants: checks dropped, behaviour kept ─────────────────

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai___strlen_chk(s: *const c_char, _n: size_t) -> size_t {
    unsafe { libc::strlen(s) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai___strchr_chk(s: *const c_char, c: c_int, _n: size_t) -> *mut c_char {
    unsafe { libc::strchr(s, c) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai___strncpy_chk2(d: *mut c_char, s: *const c_char, n: size_t, _dl: size_t, _sl: size_t) -> *mut c_char {
    unsafe { libc::strncpy(d, s, n) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai___write_chk(fd: c_int, b: *const c_void, c: size_t, _bl: size_t) -> ssize_t {
    unsafe { libc::write(fd, b, c) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai___sendto_chk(fd: c_int, b: *const c_void, len: size_t, _bl: size_t, fl: c_int, a: *const sockaddr, al: socklen_t) -> ssize_t {
    unsafe { libc::sendto(fd, b, len, fl, a, al) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai___FD_SET_chk(fd: c_int, s: *mut libc::fd_set, _n: size_t) {
    unsafe { libc::FD_SET(fd, s) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai___FD_CLR_chk(fd: c_int, s: *mut libc::fd_set, _n: size_t) {
    unsafe { libc::FD_CLR(fd, s) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai___FD_ISSET_chk(fd: c_int, s: *const libc::fd_set, _n: size_t) -> c_int {
    unsafe { libc::FD_ISSET(fd, s) as c_int }
}

/// bionic's strerror_r is POSIX (int); its GNU one is __gnu_strerror_r.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_strerror_r(e: c_int, buf: *mut c_char, n: size_t) -> c_int {
    unsafe { __xpg_strerror_r(e, buf, n) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai___gnu_strerror_r(e: c_int, buf: *mut c_char, n: size_t) -> *mut c_char {
    unsafe extern "C" {
        #[link_name = "strerror_r"]
        fn gnu_strerror_r(e: c_int, buf: *mut c_char, n: size_t) -> *mut c_char;
    }
    unsafe { gnu_strerror_r(e, buf, n) }
}

#[unsafe(no_mangle)]
pub extern "C" fn ruvai___gcov_noop() {}

// ── sysconf: bionic numbers its names differently ───────────────────────────
// bionic values from <bits/sysconf.h>; anything unmapped is logged.

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_sysconf(name: c_int) -> c_long {
    let g = match name {
        0x00 => libc::_SC_ARG_MAX,
        0x05 => libc::_SC_CHILD_MAX,
        0x06 => libc::_SC_CLK_TCK,
        0x0a => libc::_SC_NGROUPS_MAX,
        0x0b => libc::_SC_OPEN_MAX,
        0x27 | 0x28 => libc::_SC_PAGESIZE,
        0x60 => libc::_SC_NPROCESSORS_CONF,
        0x61 => libc::_SC_NPROCESSORS_ONLN,
        0x62 => libc::_SC_PHYS_PAGES,
        0x63 => libc::_SC_AVPHYS_PAGES,
        _ => {
            eprint_line(&format!("[W/ruvai-droid] sysconf({name:#x}) not mapped\n"));
            unsafe { *__errno_location() = libc::EINVAL };
            return -1;
        }
    };
    unsafe { libc::sysconf(g) }
}

// ── Signals: bionic's LP64 sigset_t is 8 bytes, glibc's 128 ─────────────────

type BSigset = u64;

#[repr(C)]
pub struct BSigaction {
    handler: usize, // sa_handler / sa_sigaction
    flags: c_int,
    restorer: usize,
    mask: BSigset,
}

unsafe fn to_glibc(b: BSigset) -> libc::sigset_t {
    let mut g: libc::sigset_t = unsafe { std::mem::zeroed() };
    unsafe { libc::sigemptyset(&mut g) };
    for s in 1..=64 {
        if b & (1 << (s - 1)) != 0 {
            unsafe { libc::sigaddset(&mut g, s) };
        }
    }
    g
}

unsafe fn from_glibc(g: &libc::sigset_t) -> BSigset {
    (1..=64).filter(|&s| unsafe { libc::sigismember(g, s) } == 1).fold(0, |b, s| b | 1 << (s - 1))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_sigemptyset(s: *mut BSigset) -> c_int {
    unsafe { *s = 0 };
    0
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_sigfillset(s: *mut BSigset) -> c_int {
    unsafe { *s = !0 };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_pthread_sigmask(how: c_int, set: *const BSigset, old: *mut BSigset) -> c_int {
    let gs = (!set.is_null()).then(|| unsafe { to_glibc(*set) });
    let mut go: libc::sigset_t = unsafe { std::mem::zeroed() };
    let r = unsafe { libc::pthread_sigmask(how, gs.as_ref().map_or(std::ptr::null(), |g| g), if old.is_null() { null_mut() } else { &mut go }) };
    if r == 0 && !old.is_null() {
        unsafe { *old = from_glibc(&go) };
    }
    r
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_sigaction(sig: c_int, act: *const BSigaction, old: *mut BSigaction) -> c_int {
    const SA_RESTORER: c_int = 0x0400_0000; // glibc supplies its own
    let ga = (!act.is_null()).then(|| {
        let a = unsafe { &*act };
        let mut ga: libc::sigaction = unsafe { std::mem::zeroed() };
        ga.sa_sigaction = a.handler;
        ga.sa_flags = a.flags & !SA_RESTORER;
        ga.sa_mask = unsafe { to_glibc(a.mask) };
        ga
    });
    let mut go: libc::sigaction = unsafe { std::mem::zeroed() };
    let r = unsafe { libc::sigaction(sig, ga.as_ref().map_or(std::ptr::null(), |g| g), if old.is_null() { null_mut() } else { &mut go }) };
    if r == 0 && !old.is_null() {
        unsafe { *old = BSigaction { handler: go.sa_sigaction, flags: go.sa_flags, restorer: 0, mask: from_glibc(&go.sa_mask) } };
    }
    r
}

// ── getaddrinfo: bionic puts ai_canonname before ai_addr ────────────────────

#[repr(C)]
pub struct BAddrinfo {
    ai_flags: c_int,
    ai_family: c_int,
    ai_socktype: c_int,
    ai_protocol: c_int,
    ai_addrlen: socklen_t,
    ai_canonname: *mut c_char,
    ai_addr: *mut sockaddr,
    ai_next: *mut BAddrinfo,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_getaddrinfo(node: *const c_char, service: *const c_char, bh: *const BAddrinfo, res: *mut *mut BAddrinfo) -> c_int {
    let h = (!bh.is_null()).then(|| {
        let b = unsafe { &*bh };
        let mut h: addrinfo = unsafe { std::mem::zeroed() };
        h.ai_flags = b.ai_flags;
        h.ai_family = b.ai_family;
        h.ai_socktype = b.ai_socktype;
        h.ai_protocol = b.ai_protocol;
        h
    });
    let mut g: *mut addrinfo = null_mut();
    let r = unsafe { libc::getaddrinfo(node, service, h.as_ref().map_or(std::ptr::null(), |h| h), &mut g) };
    if r != 0 {
        return r;
    }
    let mut head: *mut BAddrinfo = null_mut();
    let mut tail: *mut *mut BAddrinfo = &mut head;
    let mut p = g;
    while !p.is_null() {
        unsafe {
            let src = &*p;
            let size = std::mem::size_of::<BAddrinfo>() + src.ai_addrlen as usize;
            let n = libc::calloc(1, size) as *mut BAddrinfo;
            if n.is_null() {
                break;
            }
            let addr = n.add(1) as *mut sockaddr;
            std::ptr::copy_nonoverlapping(src.ai_addr as *const u8, addr as *mut u8, src.ai_addrlen as usize);
            *n = BAddrinfo {
                ai_flags: src.ai_flags,
                ai_family: src.ai_family,
                ai_socktype: src.ai_socktype,
                ai_protocol: src.ai_protocol,
                ai_addrlen: src.ai_addrlen,
                ai_canonname: if src.ai_canonname.is_null() { null_mut() } else { libc::strdup(src.ai_canonname) },
                ai_addr: addr,
                ai_next: null_mut(),
            };
            *tail = n;
            tail = &mut (*n).ai_next;
            p = src.ai_next;
        }
    }
    unsafe {
        libc::freeaddrinfo(g);
        *res = head;
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_freeaddrinfo(mut a: *mut BAddrinfo) {
    while !a.is_null() {
        unsafe {
            let next = (*a).ai_next;
            libc::free((*a).ai_canonname as *mut c_void);
            libc::free(a as *mut c_void);
            a = next;
        }
    }
}

// ── Semaphores: bionic's sem_t is 16 bytes, glibc's 32 ──────────────────────
// The bionic sem_t holds a pointer to a real glibc semaphore.

unsafe fn real_sem(b: *mut c_void) -> *mut libc::sem_t {
    unsafe { *(b as *mut *mut libc::sem_t) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_sem_init(b: *mut c_void, pshared: c_int, v: c_uint) -> c_int {
    unsafe {
        let s = libc::malloc(std::mem::size_of::<libc::sem_t>()) as *mut libc::sem_t;
        if s.is_null() {
            return -1;
        }
        if libc::sem_init(s, pshared, v) != 0 {
            libc::free(s as *mut c_void);
            return -1;
        }
        *(b as *mut *mut libc::sem_t) = s;
    }
    0
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_sem_destroy(b: *mut c_void) -> c_int {
    unsafe {
        let s = real_sem(b);
        let r = libc::sem_destroy(s);
        libc::free(s as *mut c_void);
        r
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_sem_wait(b: *mut c_void) -> c_int {
    unsafe { libc::sem_wait(real_sem(b)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_sem_post(b: *mut c_void) -> c_int {
    unsafe { libc::sem_post(real_sem(b)) }
}

// ── setjmp/longjmp ──────────────────────────────────────────────────────────
// Sized for bionic's x86_64 jmp_buf (11 longs): glibc's version writes 200
// bytes, which would overrun it. Callee-saved registers, stack pointer and
// return address only (no signal mask, like _setjmp).

#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_setjmp(_buf: *mut u64) -> c_int {
    core::arch::naked_asm!(
        "mov [rdi], rbx",
        "mov [rdi + 8], rbp",
        "mov [rdi + 16], r12",
        "mov [rdi + 24], r13",
        "mov [rdi + 32], r14",
        "mov [rdi + 40], r15",
        "lea rdx, [rsp + 8]",
        "mov [rdi + 48], rdx",
        "mov rdx, [rsp]",
        "mov [rdi + 56], rdx",
        "xor eax, eax",
        "ret",
    )
}

#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_longjmp(_buf: *const u64, _val: c_int) -> ! {
    core::arch::naked_asm!(
        "mov eax, esi",
        "test eax, eax",
        "jnz 2f",
        "inc eax",
        "2:",
        "mov rbx, [rdi]",
        "mov rbp, [rdi + 8]",
        "mov r12, [rdi + 16]",
        "mov r13, [rdi + 24]",
        "mov r14, [rdi + 32]",
        "mov r15, [rdi + 40]",
        "mov rsp, [rdi + 48]",
        "jmp qword ptr [rdi + 56]",
    )
}

// ── stdio: bionic's built-in streams ────────────────────────────────────────
// Older bionic code reaches stdin/stdout/stderr as &__sF[0..2] (152-byte
// FILE structs). We give it a real __sF array and translate those three
// addresses to glibc's streams in every FILE function the engine imports.

const B_FILE_SIZE: usize = 152;

#[repr(C, align(16))]
pub struct BionicFiles(pub [u8; 3 * B_FILE_SIZE]);

#[unsafe(no_mangle)]
pub static mut ruvai___sF: BionicFiles = BionicFiles([0; 3 * B_FILE_SIZE]);

fn f(file: *mut FILE) -> *mut FILE {
    let base = std::ptr::addr_of!(ruvai___sF) as usize;
    let p = file as usize;
    if p >= base && p < base + 3 * B_FILE_SIZE {
        unsafe {
            match (p - base) / B_FILE_SIZE {
                0 => stdin,
                1 => stdout,
                _ => stderr,
            }
        }
    } else {
        file
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_fflush(file: *mut FILE) -> c_int {
    unsafe { libc::fflush(if file.is_null() { file } else { f(file) }) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_vfprintf(file: *mut FILE, fmt: *const c_char, ap: VaList) -> c_int {
    unsafe { vfprintf(f(file), fmt, ap) }
}
extern "C" fn fscanf_v(file: *mut FILE, fmt: *const c_char, ap: VaList) -> c_int {
    unsafe { vfscanf(f(file), fmt, ap) }
}
va_entry!(ruvai_fprintf, 2, "rdx", ruvai_vfprintf);
va_entry!(ruvai_fscanf, 2, "rdx", fscanf_v);

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_fputs(s: *const c_char, file: *mut FILE) -> c_int {
    unsafe { libc::fputs(s, f(file)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_fwrite(b: *const c_void, sz: size_t, n: size_t, file: *mut FILE) -> size_t {
    unsafe { libc::fwrite(b, sz, n, f(file)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai___fwrite_chk2(b: *const c_void, sz: size_t, n: size_t, file: *mut FILE, _bl: size_t) -> size_t {
    unsafe { libc::fwrite(b, sz, n, f(file)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_fputc(c: c_int, file: *mut FILE) -> c_int {
    unsafe { libc::fputc(c, f(file)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_fclose(file: *mut FILE) -> c_int {
    // The built-in streams aren't really closed.
    if f(file) == file { unsafe { libc::fclose(file) } } else { 0 }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_fileno(file: *mut FILE) -> c_int {
    unsafe { libc::fileno(f(file)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_setvbuf(file: *mut FILE, b: *mut c_char, m: c_int, s: size_t) -> c_int {
    unsafe { libc::setvbuf(f(file), b, m, s) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_fgets(s: *mut c_char, n: c_int, file: *mut FILE) -> *mut c_char {
    unsafe { libc::fgets(s, n, f(file)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_fgetc(file: *mut FILE) -> c_int {
    unsafe { libc::fgetc(f(file)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_getc(file: *mut FILE) -> c_int {
    unsafe { getc(f(file)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_fread(b: *mut c_void, sz: size_t, n: size_t, file: *mut FILE) -> size_t {
    unsafe { libc::fread(b, sz, n, f(file)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_fseek(file: *mut FILE, o: c_long, w: c_int) -> c_int {
    unsafe { libc::fseek(f(file), o, w) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_fseeko(file: *mut FILE, o: off_t, w: c_int) -> c_int {
    unsafe { libc::fseeko(f(file), o, w) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_ftell(file: *mut FILE) -> c_long {
    unsafe { libc::ftell(f(file)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_ftello(file: *mut FILE) -> off_t {
    unsafe { libc::ftello(f(file)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_feof(file: *mut FILE) -> c_int {
    unsafe { libc::feof(f(file)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_ferror(file: *mut FILE) -> c_int {
    unsafe { libc::ferror(f(file)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_clearerr(file: *mut FILE) {
    unsafe { libc::clearerr(f(file)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_ungetc(c: c_int, file: *mut FILE) -> c_int {
    unsafe { libc::ungetc(c, f(file)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruvai_fputwc(c: c_uint, file: *mut FILE) -> c_uint {
    unsafe { fputwc(c, f(file)) }
}

// ── Variadic JNI entries ────────────────────────────────────────────────────
// Each forwards to the V form in the very next slot of the JNIEnv table.
// (env, obj, methodID, ...) has 3 named arguments; the Nonvirtual ones
// (env, obj, class, methodID, ...) have 4.

jni_entry!(v_from_reflected_method, 3, "rcx", 8);
jni_entry!(v_to_reflected_method, 3, "rcx", 10);
jni_entry!(v_new_object, 3, "rcx", 29);
jni_entry!(v_call_object, 3, "rcx", 35);
jni_entry!(v_call_boolean, 3, "rcx", 38);
jni_entry!(v_call_byte, 3, "rcx", 41);
jni_entry!(v_call_char, 3, "rcx", 44);
jni_entry!(v_call_short, 3, "rcx", 47);
jni_entry!(v_call_int, 3, "rcx", 50);
jni_entry!(v_call_long, 3, "rcx", 53);
jni_entry!(v_call_float, 3, "rcx", 56);
jni_entry!(v_call_double, 3, "rcx", 59);
jni_entry!(v_call_void, 3, "rcx", 62);
jni_entry!(v_nv_object, 4, "r8", 65);
jni_entry!(v_nv_boolean, 4, "r8", 68);
jni_entry!(v_nv_byte, 4, "r8", 71);
jni_entry!(v_nv_char, 4, "r8", 74);
jni_entry!(v_nv_short, 4, "r8", 77);
jni_entry!(v_nv_int, 4, "r8", 80);
jni_entry!(v_nv_long, 4, "r8", 83);
jni_entry!(v_nv_float, 4, "r8", 86);
jni_entry!(v_nv_double, 4, "r8", 89);
jni_entry!(v_nv_void, 4, "r8", 92);
jni_entry!(v_static_object, 3, "rcx", 115);
jni_entry!(v_static_boolean, 3, "rcx", 118);
jni_entry!(v_static_byte, 3, "rcx", 121);
jni_entry!(v_static_char, 3, "rcx", 124);
jni_entry!(v_static_short, 3, "rcx", 127);
jni_entry!(v_static_int, 3, "rcx", 130);
jni_entry!(v_static_long, 3, "rcx", 133);
jni_entry!(v_static_float, 3, "rcx", 136);
jni_entry!(v_static_double, 3, "rcx", 139);
jni_entry!(v_static_void, 3, "rcx", 142);

/// The variadic `…Method(...)` entries, as (JNIEnv slot, address).
pub fn jni_variadics() -> Vec<(usize, usize)> {
    let e = |slot: usize, f: unsafe extern "C" fn()| (slot, f as usize);
    vec![
        e(7, v_from_reflected_method),
        e(9, v_to_reflected_method),
        e(28, v_new_object),
        e(34, v_call_object),
        e(37, v_call_boolean),
        e(40, v_call_byte),
        e(43, v_call_char),
        e(46, v_call_short),
        e(49, v_call_int),
        e(52, v_call_long),
        e(55, v_call_float),
        e(58, v_call_double),
        e(61, v_call_void),
        e(64, v_nv_object),
        e(67, v_nv_boolean),
        e(70, v_nv_byte),
        e(73, v_nv_char),
        e(76, v_nv_short),
        e(79, v_nv_int),
        e(82, v_nv_long),
        e(85, v_nv_float),
        e(88, v_nv_double),
        e(91, v_nv_void),
        e(114, v_static_object),
        e(117, v_static_boolean),
        e(120, v_static_byte),
        e(123, v_static_char),
        e(126, v_static_short),
        e(129, v_static_int),
        e(132, v_static_long),
        e(135, v_static_float),
        e(138, v_static_double),
        e(141, v_static_void),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" {
        fn snprintf(buf: *mut c_char, n: size_t, fmt: *const c_char, ...) -> c_int;
    }

    extern "C" fn format_into(buf: *mut c_char, fmt: *const c_char, ap: VaList) -> c_int {
        unsafe { vsnprintf(buf, 256, fmt, ap) }
    }
    va_entry!(test_format, 2, "rdx", format_into);

    #[test]
    fn variadic_trampoline_matches_snprintf() {
        // Integers past the 6 argument registers land on the stack, doubles
        // in xmm registers: both must come through.
        let f: unsafe extern "C" fn(*mut c_char, *const c_char, ...) -> c_int = unsafe { std::mem::transmute(test_format as unsafe extern "C" fn()) };
        let fmt = c"%d %s %.2f %d %d %d %d %.1f %ld";
        let mut a = [0 as c_char; 256];
        let mut b = [0 as c_char; 256];
        unsafe {
            f(a.as_mut_ptr(), fmt.as_ptr(), 1, c"two".as_ptr(), 3.25f64, 4, 5, 6, 7, 8.5f64, 9i64);
            snprintf(b.as_mut_ptr(), 256, fmt.as_ptr(), 1, c"two".as_ptr(), 3.25f64, 4, 5, 6, 7, 8.5f64, 9i64);
            assert_eq!(std::ffi::CStr::from_ptr(a.as_ptr()), std::ffi::CStr::from_ptr(b.as_ptr()));
            assert_eq!(std::ffi::CStr::from_ptr(a.as_ptr()).to_str().unwrap(), "1 two 3.25 4 5 6 7 8.5 9");
        }
    }

    /// setjmp, then longjmp(val) back to it: returns what setjmp returned
    /// the second time. In assembly, because Rust code can't call a
    /// function that returns twice.
    #[unsafe(naked)]
    unsafe extern "C" fn jump_once(_buf: *mut u64, _val: c_int) -> c_int {
        core::arch::naked_asm!(
            "push rbx",
            "push r12",
            "sub rsp, 8",
            "mov rbx, rdi",
            "mov r12d, esi",
            "call {setjmp}",
            "test eax, eax",
            "jnz 2f",
            "mov rdi, rbx",
            "mov esi, r12d",
            "call {longjmp}",
            "2:",
            "add rsp, 8",
            "pop r12",
            "pop rbx",
            "ret",
            setjmp = sym ruvai_setjmp,
            longjmp = sym ruvai_longjmp,
        )
    }

    #[test]
    fn setjmp_longjmp_round_trip() {
        let mut buf = [0u64; 11];
        assert_eq!(unsafe { jump_once(buf.as_mut_ptr(), 7) }, 7);
        // longjmp(0) makes setjmp return 1.
        assert_eq!(unsafe { jump_once(buf.as_mut_ptr(), 0) }, 1);
    }

    #[test]
    fn builtin_streams_map_to_glibc() {
        let base = std::ptr::addr_of_mut!(ruvai___sF) as *mut u8;
        unsafe {
            assert_eq!(f(base.add(2 * B_FILE_SIZE) as *mut FILE), stderr);
            assert_eq!(f(base as *mut FILE), stdin);
        }
        let other = 0x1000 as *mut FILE;
        assert_eq!(f(other), other);
    }

    #[test]
    fn sigset_round_trip() {
        let b: BSigset = (1 << 1) | (1 << 9) | (1 << 63);
        unsafe { assert_eq!(from_glibc(&to_glibc(b)), b) };
    }
}
