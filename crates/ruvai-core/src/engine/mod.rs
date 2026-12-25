//! Engines: what actually runs the game.
//!
//! * `WindowsPlayer` / `MacPlayer`: the official Roblox player, installed and
//!   launched by Ruvai (like Kuro).
//! * `Droid`: Linux, Roblox's Android app run by Ruvai's own runtime
//!   (ruvai-droid). Ruvai keeps the app up to date itself ([`roblox_apk`]).
//! * `MacOnLinux`: Linux, Roblox's macOS app run by Ruvai's fork of Rosemary
//!   ([`macrun`]).
//!
//! Adding an engine = a new variant here plus `prepare` and `spawn` arms.

pub mod apksig;
pub mod colorfont;
pub mod emoji;
#[cfg(target_os = "linux")]
pub mod fx;
pub mod reshade;
pub mod icon_cache;
pub mod roblox_apk;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod droid;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod macrun;
pub mod modgen;
pub mod mods;
pub mod player;
pub mod sky;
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
    Droid,
    MacOnLinux,
}

impl EngineKind {
    pub fn id(self) -> &'static str {
        match self {
            Self::WindowsPlayer => "windows-player",
            Self::MacPlayer => "mac-player",
            Self::Droid => "droid",
            Self::MacOnLinux => "ruvai-mac",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::WindowsPlayer => "Roblox Player (Windows)",
            Self::MacPlayer => "Roblox Player (macOS)",
            Self::Droid => "Ruvai Droid (Android build)",
            Self::MacOnLinux => "Ruvai Mac (macOS build)",
        }
    }

    pub fn platform_default() -> Self {
        if cfg!(windows) {
            Self::WindowsPlayer
        } else if cfg!(target_os = "macos") {
            Self::MacPlayer
        } else {
            Self::Droid
        }
    }

    /// Engines that can be picked on this OS.
    pub fn available() -> Vec<Self> {
        if cfg!(windows) {
            vec![Self::WindowsPlayer]
        } else if cfg!(target_os = "macos") {
            vec![Self::MacPlayer]
        } else {
            let mut v = vec![Self::Droid];
            if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
                v.push(Self::MacOnLinux);
            }
            v
        }
    }

    pub fn from_id(id: &str) -> Self {
        Self::available().into_iter().find(|e| e.id() == id).unwrap_or_else(Self::platform_default)
    }

    pub fn current() -> Self {
        // RUVAI_ENGINE tries another engine without changing the settings.
        match std::env::var("RUVAI_ENGINE") {
            Ok(id) if !id.is_empty() => Self::from_id(&id),
            _ => Self::from_id(&crate::settings::settings().engine),
        }
    }

    /// One shared install (player) vs. one profile per account (Droid, Mac on
    /// Linux).
    pub fn per_account_profiles(self) -> bool {
        matches!(self, Self::Droid | Self::MacOnLinux)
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
    /// Ruvai Droid: the Android client's own logs, named like the player's.
    Droid,
}

impl LogKind {
    pub fn matches(self, name: &str) -> bool {
        match self {
            Self::Player | Self::Droid => name.contains("_Player_") && !name.to_ascii_lowercase().contains("crashhandler") && name.ends_with(".log"),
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
        EngineKind::MacOnLinux => {
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            {
                macrun::program()?;
                let version = player::ensure_installed(player::Os::Mac, progress, false).await?;
                Ok(Prepared::MacOnLinux { prefix: macrun::profile(user_id), version })
            }
            #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
            bail!("Ruvai Mac runs on x86-64 Linux only.")
        }
        EngineKind::Droid => {
            let report = ruvai_droid::probe();
            if !report.can_run_games {
                bail!(
                    "Ruvai Droid can't run games here ({}).",
                    report.summary
                );
            }
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            {
                droid::program()?;
                let roblox = roblox_apk::ensure(progress).await?;
                progress(Progress::ready(&roblox.version, &format!("Roblox {} ready", roblox.version)));
                let apk = roblox.apk();
                let who = user_id.and_then(|u| crate::accounts::ACCOUNTS.get(u)).map(|a| droid::Who {
                    user_id: a.user_id,
                    username: a.username.clone(),
                    display_name: a.display_name.clone(),
                });
                let home = droid::profile(user_id);
                droid::apply_mods(&home, &apk, &roblox.version)?;
                Ok(Prepared::Droid { home, apk, who })
            }
            #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
            bail!("Ruvai Droid runs on x86-64 Linux only.")
        }
    }
}

pub enum Prepared {
    Player { os: player::Os, version: String },
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    Droid { home: PathBuf, apk: PathBuf, who: Option<droid::Who> },
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    MacOnLinux { prefix: PathBuf, version: String },
}

/// Start the client with a roblox-player: URI (None = just open the app).
pub async fn spawn(p: &Prepared, uri: Option<&str>) -> Result<Spawned> {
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
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        Prepared::MacOnLinux { prefix, version } => {
            let child = macrun::spawn(prefix, version, uri)?;
            Ok(Spawned { child, log_dir: macrun::log_dir(prefix), log_kind: LogKind::Player })
        }
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        Prepared::Droid { home, apk, who } => {
            // The ticket becomes the profile's own session; the runtime is
            // given the URI for where to go.
            if let Some(u) = uri {
                droid::sign_in(home, u).await?;
            }
            let child = droid::spawn(home, apk, who.as_ref(), uri)?;
            Ok(Spawned { child, log_dir: droid::log_dir(home), log_kind: LogKind::Droid })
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

/// Stop a client Ruvai started (its whole process group on Unix, so
/// anything it started goes with it).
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
