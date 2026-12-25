//! Ruvai Mac: Roblox's macOS apps (Player and Studio) on Linux, run by
//! Ruvai's fork of Rosemary, a macOS compatibility layer shipped next to
//! Ruvai as the `ruvai-mac` program.
//!
//! * The apps come straight from Roblox's own CDN, like on a Mac.
//! * Each account has its own prefix (a small macOS-shaped folder), so
//!   sessions stay apart and several accounts can run at once.
//! * The Mac app redeems the launch ticket itself, as it does on macOS.
//! * What Rosemary is told follows Quadra's launcher (MIT, QuadraHQ).

use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{Context, Result, bail};

use super::{Progress, ProgressFn, player};
use crate::settings::{self, MacPrefs};
use crate::{http, paths};

/// Prefixes live under Ruvai's data folder: `MacProfiles/<user id>`, or
/// `MacProfiles/browser` for links from the browser.
pub fn profile(user_id: Option<u64>) -> PathBuf {
    paths::mac_profiles().join(user_id.map(|u| u.to_string()).unwrap_or_else(|| "browser".into()))
}

/// Studio signs in by itself and keeps its own prefix.
fn studio_profile() -> PathBuf {
    paths::mac_profiles().join("studio")
}

/// The runtime program: next to Ruvai's own executable (or `RUVAI_MAC`, for
/// development).
pub fn program() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("RUVAI_MAC").map(PathBuf::from).filter(|p| p.is_file()) {
        return Ok(p);
    }
    let exe = std::env::current_exe().context("can't find Ruvai's own program")?;
    let p = exe.with_file_name("ruvai-mac");
    if p.is_file() {
        return Ok(p);
    }
    bail!("The Ruvai Mac runtime isn't installed (expected {}).", p.display())
}

/// The guest's user is named after the host's.
fn user_name() -> String {
    // SAFETY: getpwuid returns null or a record whose name is a C string that
    // stays valid until the next call; it is copied at once.
    unsafe {
        let pw = libc::getpwuid(libc::geteuid());
        if !pw.is_null() && !(*pw).pw_name.is_null() {
            if let Ok(n) = std::ffi::CStr::from_ptr((*pw).pw_name).to_str() {
                if !n.is_empty() {
                    return n.to_string();
                }
            }
        }
    }
    std::env::var("USER").ok().filter(|n| !n.is_empty()).unwrap_or_else(|| "user".into())
}

fn guest_home(prefix: &Path) -> PathBuf {
    prefix.join("root/Users").join(user_name())
}

/// Roblox's log files for a prefix.
pub fn log_dir(prefix: &Path) -> PathBuf {
    guest_home(prefix).join("Library/Logs/Roblox")
}

/// Where the game saves screenshots, for each account.
pub fn pictures() -> Vec<PathBuf> {
    let all = std::fs::read_dir(paths::mac_profiles()).into_iter().flatten().flatten();
    all.map(|e| guest_home(&e.path()).join("Pictures/Roblox")).collect()
}

/// How the guest sees a file of the host.
fn guest_path(host: &Path) -> PathBuf {
    Path::new("/Volumes/Host").join(host.strip_prefix("/").unwrap_or(host))
}

/// The runtime's settings, as its environment variables.
fn environment(prefix: &Path, m: &MacPrefs) -> Vec<(&'static str, String)> {
    let mut env = vec![
        ("ROSEMARY_PREFIX", prefix.display().to_string()),
        // The base system (about 200 MB unpacked, per prefix) is checked
        // against hashes built into the runtime.
        ("ROSEMARY_PREFIX_SETUP", "download".into()),
        ("ROSEMARY_DECORATIONS", if m.system_title_bar { "server" } else { "client" }.into()),
        // Control-click is a plain click: crouching must not right-click.
        ("ROSEMARY_PLAIN_CTRL_CLICK", "1".into()),
        ("ROSEMARY_COMMAND_KEY", "super+ctrl:edit".into()),
    ];
    if !m.menu_bar {
        env.push(("ROSEMARY_MENU", "none".into()));
    }
    if m.opengl {
        env.push(("VK_DRIVER_FILES", "/dev/null".into()));
        env.push(("ROSEMARY_SWAP_INTERVAL", if m.display_sync { "1" } else { "0" }.into()));
    } else {
        // Never "immediate": it has taken GNOME Shell down with it.
        env.push(("ROSEMARY_METAL_PRESENTATION_MODE", "mailbox".into()));
        if m.display_sync {
            env.push(("ROSEMARY_METAL_DISPLAY_SYNC", "1".into()));
        }
        if !m.gpu.is_empty() {
            env.push(("MESA_VK_DEVICE_SELECT", m.gpu.clone()));
            env.push(("MESA_VK_DEVICE_SELECT_FORCE_DEFAULT_DEVICE", "1".into()));
        }
    }
    if m.mangohud {
        env.push(("MANGOHUD", "1".into()));
    }
    env
}

/// The refresh rate to tell Roblox, which never draws faster than the screen
/// says it can show, whatever its own frame rate setting. None leaves the
/// screen's own. Frames still go out in mailbox mode, so nothing tears.
fn reported_refresh(cap: u32, display_sync: bool) -> Option<u32> {
    // Roblox may wake once per refresh, so "unlimited" stops at 500.
    (cap > 60 && !display_sync).then(|| cap.min(500))
}

fn command(prefix: &Path, m: &MacPrefs) -> Result<tokio::process::Command> {
    let runtime = program()?;
    // A launch wrapper ("gamemoderun") goes in front.
    let mut words = m.wrapper.split_whitespace();
    let mut cmd = match words.next() {
        Some(w) => {
            let mut c = tokio::process::Command::new(w);
            c.args(words).arg(&runtime);
            c
        }
        None => tokio::process::Command::new(&runtime),
    };
    // Host GIO modules don't belong in the runtime's web views.
    cmd.env_remove("GIO_EXTRA_MODULES");
    cmd.env_remove("ROSEMARY_METAL_PRESENTATION_MODE");
    cmd.envs(environment(prefix, m));
    Ok(cmd)
}

/// Make the prefix's folder, readable by this user only: it holds a session.
fn ensure_private(prefix: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(prefix)?;
    std::fs::set_permissions(prefix, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

fn start(prefix: &Path, mut cmd: tokio::process::Command, log: &str) -> Result<tokio::process::Child> {
    let out = std::fs::File::create(prefix.join(log))?;
    cmd.stdin(Stdio::null()).stdout(out.try_clone()?).stderr(out);
    cmd.process_group(0);
    cmd.kill_on_drop(false);
    cmd.spawn().context("couldn't start Ruvai Mac")
}

// ── Closing ─────────────────────────────────────────────────────────────────
// Roblox ignores a polite SIGTERM here, and it starts helpers in sessions of
// their own (a menu bar app, a crash handler, the prefix's process server)
// that outlive it. So a client is closed by its prefix: every process of the
// runtime that was given exactly this prefix, and nothing else.

/// Does this process (its /proc command line and environment) belong to the
/// runtime, in this prefix?
fn in_prefix(cmdline: &[u8], environ: &[u8], prefix: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let runtime = cmdline.split(|b| *b == 0).any(|a| a.ends_with(b"/ruvai-mac"));
    let wanted = [b"ROSEMARY_PREFIX=", prefix.as_os_str().as_bytes()].concat();
    runtime && environ.split(|b| *b == 0).any(|v| v == wanted)
}

/// The prefix's processes, each with whether it is the game itself.
fn processes(prefix: &Path) -> Vec<(i32, bool)> {
    let me = std::process::id() as i32;
    let Ok(rd) = std::fs::read_dir("/proc") else { return vec![] };
    rd.flatten()
        .filter_map(|e| {
            let pid: i32 = e.file_name().to_str()?.parse().ok()?;
            let cmdline = std::fs::read(e.path().join("cmdline")).ok()?;
            let environ = std::fs::read(e.path().join("environ")).ok()?;
            if pid == me || !in_prefix(&cmdline, &environ, prefix) {
                return None;
            }
            let game = cmdline.split(|b| *b == 0).any(|a| a.ends_with(b"/RobloxPlayer.app"));
            Some((pid, game))
        })
        .collect()
}

/// SIGKILL takes a moment to finish; wait for it (half a second at most).
fn wait_gone(prefix: &Path) {
    for _ in 0..25 {
        if processes(prefix).is_empty() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn signal(prefix: &Path, signal: i32) {
    for (pid, _) in processes(prefix) {
        // SAFETY: a plain signal to a process just seen in this prefix.
        unsafe { libc::kill(pid, signal) };
    }
}

/// Close the client in this prefix and its helpers. Asks first, then insists
/// a second later: sooner than a rejoin starts the next client here.
pub fn close(prefix: PathBuf) {
    signal(&prefix, libc::SIGTERM);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(1));
        signal(&prefix, libc::SIGKILL);
    });
}

/// Clear up helpers left behind once the game itself is gone.
pub fn clear_leftovers(prefix: &Path) {
    let left = processes(prefix);
    if !left.is_empty() && !left.iter().any(|(_, game)| *game) {
        signal(prefix, libc::SIGKILL);
        wait_gone(prefix);
    }
}

const CHANNEL_FILE: &str = "Library/Preferences/com.roblox.RobloxPlayerChannel.plist";
const LIVE_CHANNEL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\t<key>www.roblox.com</key>\n\t<string></string>\n</dict>\n</plist>\n";

/// Roblox can save a test channel for itself, and then runs its own installer
/// at every start. Ruvai installs the version, so keep the saved one live.
fn keep_channel_live(prefix: &Path) {
    let f = guest_home(prefix).join(CHANNEL_FILE);
    if f.is_file() && std::fs::read(&f).ok().as_deref() != Some(LIVE_CHANNEL.as_bytes()) {
        if let Err(e) = std::fs::write(&f, LIVE_CHANNEL) {
            tracing::warn!("couldn't reset Roblox's channel: {e}");
        }
    }
}

// ── Frame rate ──────────────────────────────────────────────────────────────

/// Where a value stands in Roblox's settings file.
fn setting(xml: &str, kind: &str, name: &str) -> Option<std::ops::Range<usize>> {
    let open = format!("<{kind} name=\"{name}\">");
    let start = xml.find(&open)? + open.len();
    let end = start + xml[start..].find(&format!("</{kind}>"))?;
    Some(start..end)
}

/// Roblox's own "Maximum frame rate" for Ruvai's cap, given what it is now
/// and what Ruvai last wrote. -1 is Roblox's default, which is 60. With no cap
/// set in Ruvai, a choice made in the game's own menu is left alone; only a
/// cap Ruvai wrote is taken back.
fn framerate(cap: u32, now: i64, wrote: Option<i64>) -> i64 {
    match cap {
        0 if wrote == Some(now) => -1,
        0 => now,
        n => n as i64,
    }
}

/// Give Roblox Ruvai's frame rate cap and window mode. The desktop client
/// takes neither from outside, so they go in its settings file, which it
/// writes on its first run in a prefix (until then there's nothing to change).
fn apply_game_settings(prefix: &Path, cap: u32, window_mode: &str) -> Result<()> {
    let dir = guest_home(prefix).join("Library/Roblox");
    let ours = prefix.join("ruvai-fps-cap");
    let file = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let v: u32 = n.strip_prefix("GlobalBasicSettings_")?.strip_suffix(".xml")?.parse().ok()?;
            Some((v, e.path()))
        })
        .max();
    let Some((_, file)) = file else { return Ok(()) };
    let old = std::fs::read_to_string(&file)?;
    let mut xml = old.clone();
    let rate = setting(&xml, "int", "FramerateCap").and_then(|r| Some((r.clone(), xml[r].trim().parse::<i64>().ok()?)));
    let mut capped = None;
    if let Some((range, now)) = rate {
        let wrote = std::fs::read_to_string(&ours).ok().and_then(|t| t.trim().parse().ok());
        let want = framerate(cap, now, wrote);
        xml.replace_range(range, &want.to_string());
        capped = Some(want);
    }
    // Wayland has one way to cover the screen, so borderless is full screen.
    if let Some(range) = setting(&xml, "bool", "Fullscreen") {
        xml.replace_range(range, if window_mode == "windowed" { "false" } else { "true" });
    }
    if xml != old {
        // Whole or not at all: this file holds every setting of the game.
        let tmp = file.with_extension("xml.ruvai");
        std::fs::write(&tmp, xml)?;
        std::fs::rename(&tmp, &file)?;
    }
    match capped {
        Some(want) if cap != 0 => std::fs::write(ours, want.to_string())?,
        Some(_) => drop(std::fs::remove_file(ours)),
        None => {}
    }
    Ok(())
}

/// Tell the runtime which display is the main one, as a Mac app opens there.
/// Wayland doesn't say, and SDL would take the one furthest left.
fn main_display(cmd: &mut tokio::process::Command, want: &str) {
    let all = ruvai_droid::window::monitors();
    if let Some(m) = ruvai_droid::window::pick_monitor(&all, want) {
        cmd.env("SDL_VIDEO_DISPLAY_PRIORITY", &m.name);
    }
}

/// Start the Player in an account's prefix.
pub fn spawn(prefix: &Path, version: &str, uri: Option<&str>) -> Result<tokio::process::Child> {
    ensure_private(prefix)?;
    clear_leftovers(prefix);
    let s = settings::settings();
    if s.channel.is_empty() || s.channel.eq_ignore_ascii_case("live") {
        keep_channel_live(prefix);
    }
    // A running game would write its own settings back over these.
    if processes(prefix).is_empty() {
        if let Err(e) = apply_game_settings(prefix, s.fps_cap, &s.window_mode) {
            tracing::warn!("couldn't set Roblox's frame rate and window: {e:#}");
        }
    }
    let mut cmd = command(prefix, &s.mac)?;
    main_display(&mut cmd, &s.game_display);
    if !s.mac.opengl {
        super::fx::adopt();
        cmd.envs(super::fx::environment(&crate::settings::settings().fx));
    }
    if let Some(hz) = reported_refresh(s.fps_cap, s.mac.display_sync) {
        cmd.env("ROSEMARY_SCREEN_REFRESH_RATE", hz.to_string());
    }
    cmd.arg(player::version_dir(version).join("RobloxPlayer.app"));
    if let Some(u) = uri {
        cmd.arg("-protocolString").arg(u);
    }
    start(prefix, cmd, "ruvai-mac.log")
}

// ── Studio ──────────────────────────────────────────────────────────────────

/// What Studio opens.
#[derive(Clone, Debug, PartialEq)]
pub enum StudioTarget {
    Start,
    /// A roblox-studio: or roblox-studio-auth: link.
    Link(String),
    Place(PathBuf),
}

pub fn is_studio_link(uri: &str) -> bool {
    let l = uri.to_ascii_lowercase();
    l.starts_with("roblox-studio:") || l.starts_with("roblox-studio-auth:")
}

fn studio_app(version: &str) -> PathBuf {
    player::version_dir(version).join("RobloxStudio.app")
}

fn has_studio(version: &str) -> bool {
    studio_app(version).join("Contents/MacOS/RobloxStudio").is_file()
}

pub fn studio_version() -> Option<String> {
    settings::state().studio_version.filter(|v| has_studio(v))
}

static STUDIO_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// Set while a Studio started by this copy of Ruvai is open.
static STUDIO_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a command line (NUL-separated, as in /proc) is a running Studio.
fn is_studio_process(cmdline: &[u8]) -> bool {
    let mut args = cmdline.split(|b| *b == 0);
    let runtime = args.next().is_some_and(|a| a.ends_with(b"/ruvai-mac"));
    runtime && args.any(|a| a.ends_with(b"/RobloxStudio.app"))
}

/// Is Studio open? Looks at the running processes, because a browser link
/// arrives in a second copy of Ruvai that didn't start it. Checked at most
/// once a second.
pub fn studio_running() -> bool {
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};
    if STUDIO_OPEN.load(Ordering::SeqCst) {
        return true;
    }
    static LAST: parking_lot::Mutex<Option<(Instant, bool)>> = parking_lot::Mutex::new(None);
    let mut last = LAST.lock();
    if let Some((at, open)) = *last {
        if at.elapsed() < Duration::from_secs(1) {
            return open;
        }
    }
    let open = std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()))
        .any(|e| std::fs::read(e.path().join("cmdline")).is_ok_and(|c| is_studio_process(&c)));
    *last = Some((Instant::now(), open));
    open
}

/// Install or update Studio. Returns the version to run.
pub async fn ensure_studio(progress: &ProgressFn) -> Result<String> {
    let _guard = STUDIO_LOCK.lock().await;
    let current = studio_version();
    if let Some(cur) = &current {
        if studio_running() || !settings::settings().auto_update {
            return Ok(cur.clone());
        }
    }
    progress(Progress::checking());
    let latest = http::get::<serde_json::Value>("https://clientsettingscdn.roblox.com/v2/client-version/MacStudio", None).await;
    let version = match (latest.ok().and_then(|v| v["clientVersionUpload"].as_str().map(str::to_string)), current) {
        (Some(v), _) => v,
        (None, Some(cur)) => return Ok(cur),
        (None, None) => bail!("Couldn't check the latest Roblox Studio version."),
    };
    if !has_studio(&version) {
        player::install_mac_app(&version, "RobloxStudioApp.zip", "RobloxStudio.app", progress).await?;
        if !has_studio(&version) {
            bail!("Install finished but Roblox Studio is missing.");
        }
    }
    let old = settings::state().studio_version;
    settings::STATE.update(|s| s.studio_version = Some(version.clone()));
    if let Some(old) = old.filter(|o| *o != version) {
        let _ = std::fs::remove_dir_all(studio_app(&old));
    }
    progress(Progress::ready(&version, "Roblox Studio is up to date"));
    Ok(version)
}

fn studio_args(target: &StudioTarget) -> Vec<std::ffi::OsString> {
    match target {
        StudioTarget::Start => vec![],
        StudioTarget::Link(l) => vec!["-protocolString".into(), l.into()],
        StudioTarget::Place(p) => vec!["-task".into(), "EditFile".into(), "-localPlaceFile".into(), guest_path(p).into()],
    }
}

/// Open Studio, installing it first if needed.
pub async fn launch_studio(target: StudioTarget, progress: &ProgressFn) -> Result<()> {
    use std::sync::atomic::Ordering;
    let version = ensure_studio(progress).await?;
    let prefix = studio_profile();
    ensure_private(&prefix)?;
    let s = settings::settings();
    let mut cmd = command(&prefix, &s.mac)?;
    main_display(&mut cmd, &s.game_display);
    cmd.arg(studio_app(&version));
    if studio_running() {
        // A second start hands a link (the end of a sign-in, usually) to the
        // Studio that's already open.
        match target {
            StudioTarget::Link(l) => {
                cmd.arg(l);
                let mut child = start(&prefix, cmd, "ruvai-mac-link.log")?;
                tokio::spawn(async move { child.wait().await });
                return Ok(());
            }
            _ => bail!("Roblox Studio is already open."),
        }
    }
    cmd.args(studio_args(&target));
    let mut child = start(&prefix, cmd, "ruvai-mac.log")?;
    STUDIO_OPEN.store(true, Ordering::SeqCst);
    tokio::spawn(async move {
        let _ = child.wait().await;
        STUDIO_OPEN.store(false, Ordering::SeqCst);
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(env: &'a [(&'static str, String)], k: &str) -> Option<&'a str> {
        env.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str())
    }

    #[test]
    fn never_asks_for_immediate_presentation() {
        for opengl in [false, true] {
            for display_sync in [false, true] {
                let m = MacPrefs { opengl, display_sync, ..Default::default() };
                let env = environment(Path::new("/p"), &m);
                assert!(env.iter().all(|(_, v)| v != "immediate"));
                assert_eq!(get(&env, "ROSEMARY_METAL_PRESENTATION_MODE"), (!opengl).then_some("mailbox"));
            }
        }
    }

    #[test]
    fn accounts_do_not_share_a_prefix() {
        assert_ne!(profile(Some(1)), profile(Some(2)));
        assert_ne!(profile(Some(1)), profile(None));
        assert_ne!(profile(None), studio_profile());
    }

    #[test]
    fn fps_cap_goes_in_robloxs_settings_and_comes_back_out() {
        let p = std::env::temp_dir().join(format!("ruvai-fps-{}", std::process::id()));
        let dir = guest_home(&p).join("Library/Roblox");
        // Nothing to change before Roblox's first run.
        apply_game_settings(&p, 144, "windowed").unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("GlobalBasicSettings_13.xml");
        let xml = |v: i64| format!("<Item>\n\t<bool name=\"Fullscreen\">false</bool>\n\t<int name=\"FramerateCap\">{v}</int>\n</Item>\n");
        std::fs::write(&f, xml(-1)).unwrap();
        let after = |cap| {
            apply_game_settings(&p, cap, "windowed").unwrap();
            std::fs::read_to_string(&f).unwrap()
        };
        assert_eq!(after(9999), xml(9999));
        assert_eq!(after(0), xml(-1));
        // A choice made in the game stays.
        std::fs::write(&f, xml(120)).unwrap();
        assert_eq!(after(0), xml(120));
        // The window mode, both ways.
        for mode in ["fullscreen", "borderless"] {
            apply_game_settings(&p, 0, mode).unwrap();
            assert_eq!(std::fs::read_to_string(&f).unwrap(), xml(120).replace("false", "true"));
        }
        assert_eq!(after(0), xml(120));
        std::fs::remove_dir_all(&p).unwrap();
    }

    #[test]
    fn only_a_higher_cap_changes_the_reported_refresh() {
        assert_eq!(reported_refresh(0, false), None);
        assert_eq!(reported_refresh(60, false), None);
        assert_eq!(reported_refresh(240, false), Some(240));
        assert_eq!(reported_refresh(9999, false), Some(500));
        assert_eq!(reported_refresh(9999, true), None);
    }

    #[test]
    fn closes_only_its_own_prefix() {
        let game = b"/opt/ruvai-mac\0/v/RobloxPlayer.app\0";
        let wrapped = b"gamemoderun\0/opt/ruvai-mac\0/v/RobloxPlayer.app\0";
        let env = b"HOME=/h\0ROSEMARY_PREFIX=/p/12\0";
        assert!(in_prefix(game, env, Path::new("/p/12")));
        assert!(in_prefix(wrapped, env, Path::new("/p/12")));
        // Another account whose id starts the same, and other programs.
        assert!(!in_prefix(game, env, Path::new("/p/1")));
        assert!(!in_prefix(game, b"ROSEMARY_PREFIX=/p/123\0", Path::new("/p/12")));
        assert!(!in_prefix(b"/usr/bin/bash\0", env, Path::new("/p/12")));
    }

    #[test]
    fn recognises_a_running_studio() {
        assert!(is_studio_process(b"/opt/ruvai-mac\0/v/RobloxStudio.app\0"));
        assert!(!is_studio_process(b"/opt/ruvai-mac\0/v/RobloxPlayer.app\0"));
        assert!(!is_studio_process(b"/usr/bin/ls\0/v/RobloxStudio.app\0"));
    }

    #[test]
    fn studio_opens_links_and_files() {
        assert!(is_studio_link("roblox-studio-auth:/?code=a"));
        assert!(!is_studio_link("roblox-player:1+launchmode:play"));
        assert!(studio_args(&StudioTarget::Start).is_empty());
        let a = studio_args(&StudioTarget::Place("/home/a/b c.rbxl".into()));
        assert_eq!(a.last().unwrap(), "/Volumes/Host/home/a/b c.rbxl");
    }

    /// A Mac shell that ignores SIGTERM, as Roblox does, closed by its prefix
    /// while one in another prefix keeps running. Needs two created prefixes:
    /// `RUVAI_MAC=… RUVAI_TEST_PREFIXES=/a:/b cargo test … closes_a_stubborn -- --ignored`
    #[test]
    #[ignore]
    fn closes_a_stubborn_client() {
        let both = std::env::var("RUVAI_TEST_PREFIXES").unwrap();
        let (a, b) = both.split_once(':').map(|(a, b)| (PathBuf::from(a), PathBuf::from(b))).unwrap();
        let run = |p: &Path| {
            let script = "trap '' TERM; while :; do sleep 1; done";
            let mut c = std::process::Command::new(program().unwrap());
            c.envs(environment(p, &MacPrefs::default())).args(["/bin/bash", "-c", script, "/x/RobloxPlayer.app"]);
            c.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap()
        };
        let (mut first, mut second) = (run(&a), run(&b));
        let wait = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
        wait(4000);
        // The game is still there, so nothing counts as left over.
        clear_leftovers(&a);
        wait(300);
        assert!(first.try_wait().unwrap().is_none());
        close(a.clone());
        wait(1500);
        assert!(first.try_wait().unwrap().is_some(), "still running after closing");
        assert!(processes(&a).is_empty(), "left over: {:?}", processes(&a));
        assert!(second.try_wait().unwrap().is_none(), "closed the other account too");
        close(b.clone());
        wait(1500);
        assert!(second.try_wait().unwrap().is_some() && processes(&b).is_empty());
    }

    /// Downloads the real Mac player into RUVAI_HOME (about 200 MB):
    /// `RUVAI_HOME=<empty dir> cargo test -p ruvai-core installs_the_real -- --ignored`
    #[tokio::test]
    #[ignore]
    async fn installs_the_real_player() {
        assert!(std::env::var_os("RUVAI_HOME").is_some(), "set RUVAI_HOME to an empty folder");
        paths::ensure_dirs().unwrap();
        let v = player::ensure_installed(player::Os::Mac, &super::super::no_progress(), false).await.unwrap();
        let exe = player::executable(player::Os::Mac, &v);
        use std::os::unix::fs::PermissionsExt;
        assert!(std::fs::metadata(&exe).unwrap().permissions().mode() & 0o100 != 0, "not executable");
        assert!(player::content_root(player::Os::Mac, &v).join("content/fonts").is_dir());
        assert!(exe.with_file_name("ClientSettings").join("ClientAppSettings.json").is_file());
    }
}
