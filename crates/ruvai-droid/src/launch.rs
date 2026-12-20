//! Running the app for real: what the `ruvai-droid` program does when the
//! Ruvai launcher starts it for an account.
//!
//! - The engine and its assets come from the Roblox APK (the one Sober
//!   downloads); they're unpacked once per APK version into a cache.
//! - Each account has its own profile folder (files, cache, cookies); the
//!   launcher puts the account's session in its cookie store first.
//! - What to join arrives as the launcher's `roblox-player:` URI (or a
//!   browser's `roblox:` link) and is handed to the app as the deep link it
//!   would get from Android ([`deep_link`]).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// What to run.
pub struct Options {
    pub apk: PathBuf,
    /// The account's profile (files, cache, cookies).
    pub home: PathBuf,
    /// Shared cache for unpacked APKs.
    pub cache: PathBuf,
    /// A deep link to open once the app is up.
    pub link: Option<String>,
    /// The account the profile's session belongs to.
    pub account: Option<Account>,
    /// Mod files laid over the app's assets (paths as under `assets/`).
    pub overlay: Option<PathBuf>,
}

/// Ruvai's list of the files it put in an overlay (not a mod file itself).
const OVERLAY_LIST: &str = ".ruvai-overlay.json";

fn has_files(dir: &Path) -> bool {
    std::fs::read_dir(dir).map(|rd| rd.flatten().any(|e| e.file_name() != OVERLAY_LIST && (e.path().is_file() || has_files(&e.path())))).unwrap_or(false)
}

/// The assets as the app should see them: `overlay`'s files over `src`.
/// Folders without mod files are symlinks into the shared unpacked copy, so
/// it's cheap and the shared copy is never written to. Rebuilt each start,
/// so a mod turned off is gone.
pub fn assets_view(src: &Path, overlay: &Path, view: &Path) -> std::io::Result<()> {
    let _ = std::fs::remove_dir_all(view);
    std::fs::create_dir_all(view)?;
    for e in std::fs::read_dir(src)?.flatten() {
        let name = e.file_name();
        let (s, o, d) = (e.path(), overlay.join(&name), view.join(&name));
        if o.is_dir() && s.is_dir() && has_files(&o) {
            assets_view(&s, &o, &d)?;
        } else if o.is_file() {
            std::fs::copy(&o, &d)?;
        } else {
            std::os::unix::fs::symlink(&s, &d)?;
        }
    }
    // Files and folders the mods add.
    for e in std::fs::read_dir(overlay)?.flatten() {
        let (name, o) = (e.file_name(), e.path());
        if name == OVERLAY_LIST || src.join(&name).exists() {
            continue;
        }
        copy_tree(&o, &view.join(&name))?;
    }
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)?.flatten() {
            copy_tree(&e.path(), &to.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

/// Who's signed in, as the app records it after a sign-in.
pub struct Account {
    pub user_id: u64,
    pub username: String,
    pub display_name: String,
}

/// Record the signed-in account in the app's storage
/// (`files/appData/LocalStorage/appStorage.json`, string values), as the
/// app does after signing in: with only a session cookie it shows the
/// sign-in screen. Other keys are kept.
pub fn seed_account(files: &Path, a: &Account) -> std::io::Result<()> {
    let dir = files.join("appData/LocalStorage");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("appStorage.json");
    let mut map: serde_json::Map<String, serde_json::Value> = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut put = |k: &str, v: String| {
        map.insert(k.into(), serde_json::Value::String(v));
    };
    put("UserId", a.user_id.to_string());
    put("Username", a.username.clone());
    put("DisplayName", a.display_name.clone());
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec(&map).map_err(std::io::Error::other)?)?;
    std::fs::rename(tmp, path)
}

/// A deep link the app understands, from a launcher URI.
///
/// `roblox-player:1+…+placelauncherurl:<PlaceLauncher.ashx URL>+…` becomes
/// `roblox://experiences/start?placeId=…[&gameInstanceId=…|&linkCode=…|
/// &accessCode=…]` (or `?userId=…` to follow someone); `roblox:` links are
/// already deep links. `None`: just open the app.
pub fn deep_link(uri: &str) -> Option<String> {
    let lower = uri.to_ascii_lowercase();
    if lower.starts_with("roblox:") {
        return Some(uri.to_string());
    }
    if !lower.starts_with("roblox-player:") {
        return None;
    }
    let launcher = uri.split('+').find_map(|p| p.strip_prefix("placelauncherurl:"))?;
    let launcher = percent_decode(launcher);
    let query = launcher.split_once('?')?.1;
    let q = |k: &str| {
        query.split('&').find_map(|kv| {
            let (n, v) = kv.split_once('=')?;
            n.eq_ignore_ascii_case(k).then(|| percent_decode(v))
        })
    };
    let enc = |s: String| s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    let base = "roblox://experiences/start";
    match q("request").as_deref() {
        Some("RequestFollowUser") => Some(format!("{base}?userId={}", enc(q("userId")?))),
        Some("RequestPrivateGame") => {
            let place = q("placeId")?;
            match (q("linkCode"), q("accessCode")) {
                (Some(l), _) => Some(format!("{base}?placeId={place}&linkCode={}", enc(l))),
                (None, Some(a)) => Some(format!("{base}?placeId={place}&accessCode={}", enc(a))),
                _ => Some(format!("{base}?placeId={place}")),
            }
        }
        Some("RequestGameJob") => Some(format!("{base}?placeId={}&gameInstanceId={}", q("placeId")?, enc(q("gameId")?))),
        _ => Some(format!("{base}?placeId={}", q("placeId")?)),
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Copy the APK's CA bundle where the engine looks, when it differs.
fn install_ca_bundle(from: &Path, to: &Path) -> std::io::Result<()> {
    let want = std::fs::read(from)?;
    if std::fs::read(to).is_ok_and(|have| have == want) {
        return Ok(());
    }
    std::fs::create_dir_all(to.parent().unwrap())?;
    let tmp = to.with_extension("pem.tmp");
    std::fs::write(&tmp, &want)?;
    std::fs::rename(&tmp, to)
}

/// The APK and its splits: Google Play delivers the engine in a separate
/// `split_config.x86_64.apk` next to `base.apk`.
pub fn apk_set(apk: &Path) -> Vec<PathBuf> {
    let mut v = vec![apk.to_path_buf()];
    if let Some(Ok(rd)) = apk.parent().map(std::fs::read_dir) {
        let mut splits: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p != apk && p.extension().is_some_and(|e| e == "apk")).collect();
        splits.sort();
        v.extend(splits);
    }
    v
}

/// The unpack cache folder name for an APK (and its splits), under the
/// runtime's `--cache`.
pub fn cache_key(apk: &Path) -> String {
    apk_key(&apk_set(apk))
}

/// A key for these APK files (changes when any is updated).
fn apk_key(apks: &[PathBuf]) -> String {
    let mut parts = vec![];
    for apk in apks {
        let m = std::fs::metadata(apk).ok();
        let size = m.as_ref().map(|m| m.len()).unwrap_or(0);
        let mtime = m.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
        parts.push(format!("{size:x}-{mtime:x}"));
    }
    parts.join("_")
}

/// Unpack the engine (`lib/x86_64/libroblox.so`) and `assets/` once per APK
/// version. Returns the folder holding both.
pub fn unpack(apk: &Path, cache: &Path) -> Result<PathBuf, String> {
    let apks = apk_set(apk);
    let dir = cache.join(apk_key(&apks));
    let done = dir.join(".complete");
    if done.exists() {
        return Ok(dir);
    }
    let tmp = cache.join(format!(".unpacking-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    for apk in &apks {
        let f = std::fs::File::open(apk).map_err(|e| format!("can't open {}: {e}", apk.display()))?;
        let mut zip = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| format!("{} is not an APK: {e}", apk.display()))?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
            let name = entry.name().map(|n| n.to_string()).map_err(|e| e.to_string())?;
            let out = if name == "lib/x86_64/libroblox.so" {
                tmp.join("libroblox.so")
            } else if let Some(rest) = name.strip_prefix("assets/") {
                // enclosed_name() rejects "..", absolute paths and the like.
                let Some(safe) = entry.enclosed_name() else { continue };
                let Ok(rel) = safe.strip_prefix("assets") else { continue };
                if rest.is_empty() || entry.is_dir() {
                    continue;
                }
                tmp.join("assets").join(rel)
            } else {
                continue;
            };
            if let Some(p) = out.parent() {
                std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
            }
            let mut buf = Vec::with_capacity(entry.size() as usize);
            entry.read_to_end(&mut buf).map_err(|e| format!("{name}: {e}"))?;
            std::fs::write(&out, buf).map_err(|e| format!("{}: {e}", out.display()))?;
        }
    }
    if !tmp.join("libroblox.so").exists() {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err("this APK has no x86_64 engine (lib/x86_64/libroblox.so)".into());
    }
    std::fs::write(tmp.join(".complete"), b"").map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&tmp, &dir).map_err(|e| e.to_string())?;
    // Older versions aren't needed any more.
    if let Ok(rd) = std::fs::read_dir(cache) {
        for e in rd.flatten() {
            if e.path() != dir && e.file_type().is_ok_and(|t| t.is_dir()) && !e.file_name().to_string_lossy().starts_with(".unpacking") {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    Ok(dir)
}

/// What the engine was doing when it crashed, for the message.
static STAGE: AtomicUsize = AtomicUsize::new(0);
const STAGES: [&str; 4] = ["loading", "starting the engine", "running", "exiting"];

extern "C" fn on_crash(sig: libc::c_int, info: *mut libc::siginfo_t, ctx: *mut libc::c_void) {
    unsafe {
        let uc = ctx as *mut libc::ucontext_t;
        let rip = (*uc).uc_mcontext.gregs[libc::REG_RIP as usize] as u64;
        let addr = (*info).si_addr() as u64;
        let at = crate::bionic::locate(rip).map(|(n, o)| format!("{n}+{o:#x}")).unwrap_or_else(|| format!("{rip:#x}"));
        let stage = STAGES.get(STAGE.load(Ordering::SeqCst)).copied().unwrap_or("?");
        let msg = format!("\nruvai-droid: crashed (signal {sig}) at {at}, address {addr:#x}, while {stage}\n");
        libc::write(2, msg.as_ptr() as *const libc::c_void, msg.len());
        libc::_exit(3);
    }
}

fn catch_crashes() {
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
}

/// Run the app in a window until it's closed. Returns the exit code.
pub fn run(o: &Options) -> i32 {
    let dir = match unpack(&o.apk, &o.cache) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("ruvai-droid: {e}");
            return 2;
        }
    };
    crate::android::set_apks(&apk_set(&o.apk));
    match crate::manifest::read(&o.apk) {
        Ok(info) if !info.version_name.is_empty() => {
            eprintln!("ruvai-droid: {} {}", info.package, info.version_name);
            crate::jni::java::set_app_version(&info.version_name);
        }
        Ok(_) => eprintln!("ruvai-droid: the APK has no version name; reporting {}", crate::startup::FALLBACK_APP_VERSION),
        Err(e) => eprintln!("ruvai-droid: can't read the app's version ({e}); reporting {}", crate::startup::FALLBACK_APP_VERSION),
    }
    catch_crashes();
    crate::startup::quit_on_signals();
    let bytes = match std::fs::read(dir.join("libroblox.so")) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("ruvai-droid: can't read the engine: {e}");
            return 2;
        }
    };
    let lib = match crate::loader::Library::load_android("libroblox.so", &bytes) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("ruvai-droid: can't load the engine: {e}");
            return 2;
        }
    };
    drop(bytes);
    STAGE.store(1, Ordering::SeqCst);
    for f in lib.init_functions() {
        let f: extern "C" fn() = unsafe { std::mem::transmute(*f as usize) };
        f();
    }
    let Some(on_load) = lib.sym("JNI_OnLoad") else {
        eprintln!("ruvai-droid: the engine has no JNI_OnLoad");
        return 2;
    };
    let on_load: extern "C" fn(*mut libc::c_void, *mut libc::c_void) -> i32 = unsafe { std::mem::transmute(on_load as usize) };
    on_load(crate::jni::vm(), std::ptr::null_mut());
    if let Some(l) = &o.link {
        crate::startup::open_link_when_ready(l);
        crate::startup::close_on_leave(l.contains("experiences/start"));
    }
    STAGE.store(2, Ordering::SeqCst);
    let mut assets = dir.join("assets");
    if let Some(overlay) = o.overlay.as_deref().filter(|p| has_files(p)) {
        let view = o.home.join("assets");
        crate::android::set_overlay(overlay);
        match assets_view(&assets, overlay, &view) {
            Ok(()) => assets = view,
            Err(e) => eprintln!("ruvai-droid: mods not applied: {e}"),
        }
    } else {
        let _ = std::fs::remove_dir_all(o.home.join("assets"));
    }
    let dirs = crate::startup::Dirs { files: o.home.join("files"), cache: o.home.join("cache"), external: o.home.join("external"), assets };
    for d in [&dirs.files, &dirs.cache, &dirs.external] {
        let _ = std::fs::create_dir_all(d);
    }
    // The engine's HTTPS trusts the CA bundle at `files/exe/cacert.pem`,
    // which the app's Java side copies out of the APK on Android. Without
    // it, fetching flags from Roblox's CDN fails ("HttpError: Unknown"), so
    // a new profile, a new Roblox version or a run after a crash (whose
    // flag cache the engine won't trust) can't start.
    if let Err(e) = install_ca_bundle(&dir.join("assets/ssl/cacert.pem"), &dirs.files.join("exe/cacert.pem")) {
        eprintln!("ruvai-droid: couldn't set up the CA bundle: {e}");
    }
    crate::startup::set_title(&match &o.account {
        Some(a) => format!("Ruvai Droid — {}", a.display_name),
        None => "Ruvai Droid".into(),
    });
    if let Some(a) = &o.account {
        if let Err(e) = seed_account(&dirs.files, a) {
            eprintln!("ruvai-droid: couldn't record the account: {e}");
        }
    }
    // Until the window is closed (a century is "forever").
    let p = crate::startup::run(lib, &dirs, std::time::Duration::from_secs(100 * 365 * 24 * 3600), true);
    STAGE.store(3, Ordering::SeqCst);
    eprintln!("ruvai-droid: milestones: {}", p.milestones.join(" | "));
    let peak = crate::startup::FPS_PEAK.load(Ordering::Relaxed);
    if peak > 0 {
        eprintln!("ruvai-droid: best {peak} fps ({})", crate::vulkan::present_mode_name(crate::vulkan::PRESENT_MODE.load(Ordering::SeqCst)));
    }
    let refused = crate::window::GRAB_FAILURES.load(Ordering::SeqCst);
    if refused > 0 {
        eprintln!("ruvai-droid: the pointer grab was refused {refused} times");
    }
    if !p.milestones.iter().any(|m| m == "windowShown") {
        eprintln!("ruvai-droid: no window: {}", p.steps.join("; "));
        return 1;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uri(launcher: &str) -> String {
        let enc: String = launcher.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        format!("roblox-player:1+launchmode:play+gameinfo:TICKET+launchtime:1+placelauncherurl:{enc}+browsertrackerid:1+channel:")
    }

    #[test]
    fn mods_lay_over_the_assets_without_touching_them() {
        let t = std::env::temp_dir().join(format!("ruvai-view-{}", std::process::id()));
        let (src, ov, view) = (t.join("src"), t.join("ov"), t.join("view"));
        for (p, b) in [(src.join("content/a.txt"), "a"), (src.join("content/b.txt"), "b"), (src.join("android/x.tex"), "x"), (ov.join("content/a.txt"), "A"), (ov.join("content/new.txt"), "N")] {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b).unwrap();
        }
        std::fs::write(ov.join(OVERLAY_LIST), "[]").unwrap();
        assets_view(&src, &ov, &view).unwrap();
        let read = |p: &str| std::fs::read_to_string(view.join(p)).unwrap();
        assert_eq!((read("content/a.txt"), read("content/b.txt"), read("content/new.txt"), read("android/x.tex")), ("A".into(), "b".into(), "N".into(), "x".into()));
        assert_eq!(std::fs::read_to_string(src.join("content/a.txt")).unwrap(), "a");
        assert!(std::fs::symlink_metadata(view.join("android")).unwrap().file_type().is_symlink());
        assert!(!view.join(OVERLAY_LIST).exists());
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn launcher_uris_become_deep_links() {
        let base = "https://assetgame.roblox.com/game/PlaceLauncher.ashx";
        assert_eq!(deep_link(&uri(&format!("{base}?request=RequestGame&browserTrackerId=1&placeId=606849621&isPlayTogetherGame=false"))).unwrap(), "roblox://experiences/start?placeId=606849621");
        assert_eq!(
            deep_link(&uri(&format!("{base}?request=RequestGameJob&placeId=5&gameId=ab-cd&joinAttemptId=x"))).unwrap(),
            "roblox://experiences/start?placeId=5&gameInstanceId=ab-cd"
        );
        assert_eq!(deep_link(&uri(&format!("{base}?request=RequestPrivateGame&placeId=5&linkCode=12%2034"))).unwrap(), "roblox://experiences/start?placeId=5&linkCode=12%2034");
        assert_eq!(deep_link(&uri(&format!("{base}?request=RequestFollowUser&userId=77"))).unwrap(), "roblox://experiences/start?userId=77");
        assert_eq!(deep_link("roblox-player:1+launchmode:app+gameinfo:T"), None);
        assert_eq!(deep_link("roblox://experiences/start?placeId=1").unwrap(), "roblox://experiences/start?placeId=1");
        assert_eq!(deep_link("https://example.com"), None);
    }
}
