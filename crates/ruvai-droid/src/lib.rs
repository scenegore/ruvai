//! Ruvai Droid: research toward Ruvai's own runtime for the Android build of
//! Roblox on Linux (what Sober does, but open).
//!
//! STATUS: cannot run games. This crate holds the groundwork:
//!
//! * [`inspect_apk`] reads a Roblox APK and lists its native libraries.
//! * [`elf`] parses those libraries' dynamic sections: which Android system
//!   libraries they need (DT_NEEDED) and which symbols they import. That list
//!   is exactly the surface a runtime must provide (bionic libc, libandroid,
//!   liblog, EGL/GLES/Vulkan, OpenSL/AAudio, JNI...).
//! * [`probe`] reports what the host has and what is still missing.
//!
//! Roadmap (each step is a large piece of work):
//!  1. ELF loader for Android x86_64 .so files ([`loader`]: done for
//!     Roblox's libraries; TLS and ifuncs not needed yet).
//!  2. Bionic shim mapping bionic ABI differences onto glibc.
//!  3. A minimal JNI environment + the Java classes Roblox calls into.
//!  4. Window/input (Wayland/X11), Vulkan passthrough, audio.
//!  5. Integrity: the runtime is an honest environment; it never patches the
//!     client or bypasses its anti-tamper checks (see docs/runtime-plan.md).

pub mod elf;
pub mod manifest;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod android;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod window;
mod fxmenu;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod vulkan;
pub mod text;
pub mod ktx;
pub mod cookies;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod webview;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod browser;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod audio;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod overlay;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod gamepad;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod launch;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod bionic;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod shim;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod jni;
#[cfg(all(unix, target_arch = "x86_64"))]
pub mod loader;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod startup;

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

#[derive(Clone, Debug, Default)]
pub struct ProbeReport {
    pub can_run_games: bool,
    pub summary: String,
    pub host_arch_ok: bool,
    pub vulkan_loader: bool,
    pub steps_done: Vec<&'static str>,
    pub steps_missing: Vec<&'static str>,
}

/// What the runtime can do on this machine right now.
pub fn probe() -> ProbeReport {
    let host_arch_ok = cfg!(target_arch = "x86_64");
    let vulkan_loader = ["/usr/lib64/libvulkan.so.1", "/usr/lib/libvulkan.so.1", "/usr/lib/x86_64-linux-gnu/libvulkan.so.1"]
        .iter()
        .any(|p| Path::new(p).exists());
    ProbeReport {
        can_run_games: cfg!(all(target_os = "linux", target_arch = "x86_64")) && vulkan_loader,
        summary: if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            "needs x86-64 Linux".into()
        } else if !vulkan_loader {
            "no Vulkan loader (libvulkan.so.1) found".into()
        } else {
            "experimental: runs the Android app with keyboard, mouse and gamepad".into()
        },
        host_arch_ok,
        vulkan_loader,
        steps_done: vec!["APK inspection", "ELF dynamic-section parsing", "ELF loader (map + relocate, APS2)", "bionic shim: engine constructors run", "JNI: JNI_OnLoad completes", "libandroid: assets, configuration, looper", "start-up sequence: Java-facing start-up complete (offline, cached flags)", "window: X11 ANativeWindow, EGL and Vulkan surfaces translated", "input: mouse, keys and text boxes through the app's own calls", "landing page loads online (signed out)", "sign-in with browser challenge window, reaches Home", "stays signed in (cookie store)", "joins and plays games (desktop mode: keyboard and mouse)", "mouse lock (pointer capture)", "sound (FMOD → PulseAudio)", "live text overlay", "window resizing", "gamepad (SDL2)", "clipboard paste (Ctrl+V)", "start from the Ruvai launcher (deep links, own session per account)"],
        steps_missing: vec!["mediandk / AImageReader (camera, video capture)", "packaging (Flatpak)"],
    }
}

#[derive(Clone, Debug, Default)]
pub struct NativeLib {
    pub path: String,
    pub size: u64,
    pub needed: Vec<String>,
    pub imports: usize,
    pub exports: usize,
}

#[derive(Clone, Debug, Default)]
pub struct ApkReport {
    pub entries: usize,
    pub abis: Vec<String>,
    pub libs: Vec<NativeLib>,
    /// System libraries needed across all native libs, with how many libs need each.
    pub system_deps: BTreeMap<String, usize>,
}

/// Inspect an APK (or a split APK) for native code.
pub fn inspect_apk(path: &Path) -> Result<ApkReport, String> {
    let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    let mut report = ApkReport { entries: z.len(), ..Default::default() };
    let names: Vec<String> = z.file_names().filter_map(|n| n.ok().map(|c| c.into_owned())).filter(|n| n.starts_with("lib/") && n.ends_with(".so")).collect();
    let own: Vec<String> = names.iter().filter_map(|n| n.rsplit('/').next().map(str::to_string)).collect();
    for n in names {
        if let Some(abi) = n.split('/').nth(1) {
            if !report.abis.iter().any(|a| a == abi) {
                report.abis.push(abi.to_string());
            }
        }
        let mut e = z.by_name(&n).map_err(|e| e.to_string())?;
        let mut buf = Vec::with_capacity(e.size() as usize);
        e.read_to_end(&mut buf).map_err(|e| e.to_string())?;
        let mut lib = NativeLib { path: n.clone(), size: buf.len() as u64, ..Default::default() };
        if let Ok(info) = elf::dynamic_info(&buf) {
            for d in &info.needed {
                if !own.contains(d) {
                    *report.system_deps.entry(d.clone()).or_default() += 1;
                }
            }
            lib.needed = info.needed;
            lib.imports = info.imports;
            lib.exports = info.exports;
        }
        report.libs.push(lib);
    }
    Ok(report)
}
