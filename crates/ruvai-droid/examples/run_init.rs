//! cargo run -p ruvai-droid --example run_init -- <dir with libroblox.so> [base.apk ...] [--start <assets dir> <work dir> [--window]]
//!
//! M2 check: load Roblox's libraries through the bionic shim and run their
//! constructors one by one, reporting how far start-up gets. Run it sandboxed:
//!   ulimit -v 8000000; unshare -rn timeout 60 target/debug/examples/run_init <dir>
//! (unshare -rn: no network at all). Never logs in, never opens a window.
use std::sync::atomic::{AtomicUsize, Ordering};

static CURRENT: AtomicUsize = AtomicUsize::new(usize::MAX);

extern "C" fn on_crash(sig: libc::c_int, info: *mut libc::siginfo_t, ctx: *mut libc::c_void) {
    unsafe {
        let uc = ctx as *mut libc::ucontext_t;
        let rip = (*uc).uc_mcontext.gregs[libc::REG_RIP as usize] as u64;
        let addr = (*info).si_addr() as u64;
        let at = ruvai_droid::bionic::locate(rip).map(|(n, o)| format!("{n}+{o:#x}")).unwrap_or_else(|| {
            let mut i: libc::Dl_info = std::mem::zeroed();
            if libc::dladdr(rip as *const libc::c_void, &mut i) != 0 && !i.dli_fname.is_null() {
                let f = std::ffi::CStr::from_ptr(i.dli_fname).to_string_lossy();
                if i.dli_sname.is_null() {
                    format!("{f}+{:#x}", rip - i.dli_fbase as u64)
                } else {
                    format!("{f}: {}+{:#x}", std::ffi::CStr::from_ptr(i.dli_sname).to_string_lossy(), rip - i.dli_saddr as u64)
                }
            } else {
                format!("{rip:#x}")
            }
        });
        // Who called it: the return address on top of the stack, if it's ours.
        let rsp = (*uc).uc_mcontext.gregs[libc::REG_RSP as usize] as u64;
        let ret = *(rsp as *const u64);
        let caller = ruvai_droid::bionic::locate(ret).map(|(n, o)| format!(", called from {n}+{o:#x}")).unwrap_or_default();
        let at = format!("{at}{caller}");
        let msg = format!("\ncrash: signal {sig} at {at}, fault address {addr:#x}, while running constructor #{}\n", CURRENT.load(Ordering::SeqCst));
        libc::write(2, msg.as_ptr() as *const libc::c_void, msg.len());
        libc::_exit(3);
    }
}

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("dir holding the .so files"));
    // Optional: the APK(s) whose assets/ folder AAssetManager serves.
    // --window: open an X11 window as the activity's surface (M4).
    let window = std::env::args().any(|a| a == "--window");
    let rest: Vec<String> = std::env::args().skip(2).filter(|a| a != "--window").collect();
    let cut = rest.iter().position(|a| a == "--start").unwrap_or(rest.len());
    let apks: Vec<std::path::PathBuf> = rest[..cut].iter().map(Into::into).collect();
    // M3: --start <assets dir> <work dir> runs the app's start-up sequence.
    let start = rest.get(cut + 1).zip(rest.get(cut + 2)).map(|(a, w)| (std::path::PathBuf::from(a), std::path::PathBuf::from(w)));
    ruvai_droid::android::set_apks(&apks);
    unsafe {
        let stack = vec![0u8; 256 * 1024].leak();
        let ss = libc::stack_t { ss_sp: stack.as_mut_ptr() as *mut libc::c_void, ss_flags: 0, ss_size: stack.len() };
        libc::sigaltstack(&ss, std::ptr::null_mut());
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = on_crash as *const () as usize;
        sa.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
        for s in [libc::SIGSEGV, libc::SIGBUS, libc::SIGILL, libc::SIGFPE] {
            libc::sigaction(s, &sa, std::ptr::null_mut());
        }
    }
    // Dependencies first, the engine last (it's what Java loads).
    let mut libs = vec![];
    for name in ["libroblox.so"] {
        let bytes = std::fs::read(dir.join(name)).expect("read");
        match ruvai_droid::loader::Library::load_android(name, &bytes) {
            Ok(l) => {
                println!("{name}: mapped, {} stubbed functions, {} stubbed data, {} constructors", l.report.stubbed.len(), l.report.data_stubbed.len(), l.report.init_functions);
                if !l.report.stubbed.is_empty() {
                    println!("  stubbed: {}", l.report.stubbed.join(" "));
                }
                if !l.report.data_stubbed.is_empty() {
                    println!("  stubbed data: {}", l.report.data_stubbed.join(" "));
                }
                println!("  weak, left at 0: {}", l.report.weak_null.join(" "));
                libs.push(l);
            }
            Err(e) => {
                println!("{name}: {e}");
                return;
            }
        }
    }
    for l in libs.iter().copied() {
        let total = l.init_functions().len();
        let t = std::time::Instant::now();
        for (i, f) in l.init_functions().iter().enumerate() {
            CURRENT.store(i, Ordering::SeqCst);
            let f: extern "C" fn() = unsafe { std::mem::transmute(*f as usize) };
            f();
        }
        println!("ran all {total} constructors in {:?}", t.elapsed());
        // M3: hand the engine our JavaVM, as Android's runtime would.
        if let Some(on_load) = l.sym("JNI_OnLoad") {
            CURRENT.store(usize::MAX - 2, Ordering::SeqCst);
            let f: extern "C" fn(*mut libc::c_void, *mut libc::c_void) -> i32 = unsafe { std::mem::transmute(on_load as usize) };
            let v = f(ruvai_droid::jni::vm(), std::ptr::null_mut());
            println!("JNI_OnLoad returned {v:#x}");
            let t = ruvai_droid::jni::trace().lock().unwrap();
            println!("\nJNI calls ({}):", t.calls.len());
            for c in t.calls.iter().filter(|c| c.starts_with("call ")).take(100) {
                println!("  {c}");
            }
            println!("\nnative methods registered:");
            for (c, m) in &t.natives {
                println!("  {c}: {}", m.len());
                for (n, s) in m {
                    println!("    {n} {s}");
                }
            }
            println!("\nJava methods with no handler: {:#?}", t.unhandled);
            println!("fields read but never set: {:#?}", t.unset_fields);
            println!("JNI functions hit but not implemented: {:?}", t.missing);
            drop(t);
            if let Some((assets, work)) = &start {
                CURRENT.store(usize::MAX - 3, Ordering::SeqCst);
                let dirs = ruvai_droid::startup::Dirs { files: work.join("files"), cache: work.join("cache"), external: work.join("external"), assets: assets.clone() };
                println!("\n── start-up (M3) ──");
                let p = ruvai_droid::startup::run(l, &dirs, std::time::Duration::from_secs(std::env::var("RUVAI_RUN_SECONDS").ok().and_then(|v| v.parse().ok()).unwrap_or(if window { 120 } else { 30 })), window);
                for s in &p.steps {
                    println!("  → {s}");
                }
                println!("milestones: {:?}", p.milestones);
                let t = ruvai_droid::jni::trace().lock().unwrap();
                println!("\nJava methods with no handler: {:#?}", t.unhandled);
                println!("fields read but never set: {:#?}", t.unset_fields);
                println!("JNI functions hit but not implemented: {:?}", t.missing);
                println!("\nlast JNI calls:");
                for c in t.calls.iter().rev().take(40).collect::<Vec<_>>().into_iter().rev() {
                    println!("  {c}");
                }
                std::process::exit(0);
            }
        }
        CURRENT.store(usize::MAX - 1, Ordering::SeqCst); // now in exit handlers
    }
}
