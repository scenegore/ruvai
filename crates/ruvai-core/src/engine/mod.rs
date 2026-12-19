//! Engines: what actually runs the game.
//!
//! * `WindowsPlayer` / `MacPlayer`: the official Roblox player, installed and
//!   launched by Ruvai (like Kuro).
//! * `Sober`: Linux, the Android build of Roblox through Sober.
//! * `Droid`: Ruvai's own Android runtime (ruvai-droid). Experimental and
//!   not able to run games yet; selectable only so it can be tested.
//!
//! Adding an engine = a new variant here plus `prepare` and `spawn` arms.

pub mod modgen;
pub mod mods;
pub mod player;
pub mod sober;
#[cfg(windows)]
pub mod win32;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum Phase {
    Checking,
    Downloading,
    Extracting,
    Ready,
    Error,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Progress {
    pub phase: Phase,
    pub version: Option<String>,
    pub done: usize,
    pub total: usize,
    pub message: String,
}

impl Progress {
    pub fn checking() -> Self {
        Self { phase: Phase::Checking, version: None, done: 0, total: 0, message: "Checking for Roblox updates".into() }
    }
    pub fn downloading(v: &str, done: usize, total: usize, message: String) -> Self {
        Self { phase: Phase::Downloading, version: Some(v.into()), done, total, message }
    }
    pub fn extracting(v: &str, done: usize, total: usize, message: String) -> Self {
        Self { phase: Phase::Extracting, version: Some(v.into()), done, total, message }
    }
    pub fn ready(v: &str, message: &str) -> Self {
        Self { phase: Phase::Ready, version: Some(v.into()), done: 1, total: 1, message: message.into() }
    }
    pub fn error(message: &str) -> Self {
        Self { phase: Phase::Error, version: None, done: 0, total: 0, message: message.into() }
    }
}

pub type ProgressFn = Arc<dyn Fn(Progress) + Send + Sync>;

pub fn no_progress() -> ProgressFn {
    Arc::new(|_| {})
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineKind {
    WindowsPlayer,
    MacPlayer,
    Sober,
    Droid,
}

impl EngineKind {
    pub fn id(self) -> &'static str {
        match self {
            Self::WindowsPlayer => "windows-player",
            Self::MacPlayer => "mac-player",
            Self::Sober => "sober",
            Self::Droid => "droid",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::WindowsPlayer => "Roblox Player (Windows)",
            Self::MacPlayer => "Roblox Player (macOS)",
            Self::Sober => "Sober (Android build)",
            Self::Droid => "Ruvai Droid (experimental)",
        }
    }

    pub fn platform_default() -> Self {
        if cfg!(windows) {
            Self::WindowsPlayer
        } else if cfg!(target_os = "macos") {
            Self::MacPlayer
        } else {
            Self::Sober
        }
    }

    /// Engines that can be picked on this OS.
    pub fn available() -> Vec<Self> {
        if cfg!(windows) {
            vec![Self::WindowsPlayer]
        } else if cfg!(target_os = "macos") {
            vec![Self::MacPlayer]
        } else {
            vec![Self::Sober, Self::Droid]
        }
    }

    pub fn from_id(id: &str) -> Self {
        Self::available().into_iter().find(|e| e.id() == id).unwrap_or_else(Self::platform_default)
    }

    pub fn current() -> Self {
        Self::from_id(&crate::settings::settings().engine)
    }

    /// One shared install (player) vs. one profile per account (Sober).
    pub fn per_account_profiles(self) -> bool {
        matches!(self, Self::Sober)
    }
}

/// A started client.
pub struct Spawned {
    pub child: tokio::process::Child,
    /// Where this client's log file will appear.
    pub log_dir: PathBuf,
    pub log_kind: LogKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogKind {
    /// Windows / macOS player logs (*_Player_*.log).
    Player,
    /// Sober logs (YYYY-MM-DD_hh-mm-ss.log).
    Sober,
}

impl LogKind {
    pub fn matches(self, name: &str) -> bool {
        match self {
            Self::Player => name.contains("_Player_") && !name.to_ascii_lowercase().contains("crashhandler") && name.ends_with(".log"),
            Self::Sober => sober::is_log_file(name),
        }
    }
}

/// Install / update the engine for a launch and apply flags and mods.
/// Returns an opaque "prepared" handle that `spawn` uses.
pub async fn prepare(kind: EngineKind, user_id: Option<u64>, progress: &ProgressFn) -> Result<Prepared> {
    match kind {
        EngineKind::WindowsPlayer => {
            let v = player::ensure_installed(player::Os::Windows, progress, false).await?;
            Ok(Prepared::Player { os: player::Os::Windows, version: v })
        }
        EngineKind::MacPlayer => {
            let v = player::ensure_installed(player::Os::Mac, progress, false).await?;
            Ok(Prepared::Player { os: player::Os::Mac, version: v })
        }
        EngineKind::Sober => Ok(Prepared::Sober { home: sober::prepare(user_id, progress).await? }),
        EngineKind::Droid => {
            let report = ruvai_droid::probe();
            if !report.can_run_games {
                bail!(
                    "Ruvai Droid can't run games yet ({}). Switch the engine back to Sober in Settings.",
                    report.summary
                );
            }
            bail!("Ruvai Droid is not wired up for launching yet.")
        }
    }
}

pub enum Prepared {
    Player { os: player::Os, version: String },
    Sober { home: PathBuf },
}

/// Start the client with a roblox-player: URI (None = just open the app).
pub fn spawn(p: &Prepared, uri: Option<&str>) -> Result<Spawned> {
    match p {
        Prepared::Player { os, version } => {
            let exe = player::executable(*os, version);
            let mut cmd = match os {
                player::Os::Mac => {
                    // -n: a new instance per launch (macOS multi-instance).
                    let app = exe.parent().and_then(|p| p.parent()).and_then(|p| p.parent()).unwrap().to_path_buf();
                    let mut c = tokio::process::Command::new("open");
                    c.arg("-n").arg("-W").arg("-a").arg(app);
                    if let Some(u) = uri {
                        c.arg("--args").arg(u);
                    }
                    c
                }
                player::Os::Windows => {
                    #[cfg(windows)]
                    if crate::settings::settings().multi_instance {
                        win32::enable_multi_instance();
                    }
                    let mut c = tokio::process::Command::new(&exe);
                    if let Some(u) = uri {
                        c.arg(u);
                    } else {
                        c.arg("--app");
                    }
                    c.current_dir(player::version_dir(version));
                    c
                }
            };
            cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
            let child = cmd.spawn()?;
            Ok(Spawned { child, log_dir: player::log_dir(*os), log_kind: LogKind::Player })
        }
        Prepared::Sober { home } => {
            let child = sober::spawn(home, uri)?;
            Ok(Spawned { child, log_dir: sober::log_dir(home), log_kind: LogKind::Sober })
        }
    }
}

/// Is a process with this executable name running?
pub fn process_running(name: &str) -> bool {
    #[cfg(windows)]
    {
        std::process::Command::new("tasklist")
            .args(["/FI", &format!("IMAGENAME eq {name}"), "/NH"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains(&name.to_ascii_lowercase()))
            .unwrap_or(true)
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("pgrep").arg("-x").arg(name).output().map(|o| !o.stdout.is_empty()).unwrap_or(true)
    }
}

/// Stop a client Ruvai started (its whole process group on Unix, so Sober's
/// sandbox goes with it).
pub fn kill_pid(pid: u32) {
    #[cfg(unix)]
    unsafe {
        if libc::kill(-(pid as i32), libc::SIGTERM) != 0 {
            libc::kill(pid as i32, libc::SIGTERM);
        }
    }
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).status();
    }
}
