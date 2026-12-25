//! Warm start: keep everything a launch needs ready, without keeping a
//! hidden Roblox process around.
//!
//! * Engine: installed, updated and with flags/mods applied ahead of time.
//! * Files: the client's binaries / APK read into the OS page cache, so the
//!   game process starts from RAM instead of disk.
//! * Network: TLS connections to Roblox kept open in the HTTP pool.
//! * Tickets: when the UI shows a Play button for an account, a launch ticket
//!   is fetched in advance and used if Play is pressed within ~45 s.

use crate::accounts::{ACCOUNTS, now_ms};
use crate::engine::{self, EngineKind};
use crate::{auth, paths, settings};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const TICKET_TTL_MS: i64 = 45_000;

static TICKETS: LazyLock<Mutex<HashMap<u64, (String, i64)>>> = LazyLock::new(Default::default);
static PRIMING: LazyLock<Mutex<HashMap<u64, i64>>> = LazyLock::new(Default::default);
static STARTED: std::sync::Once = std::sync::Once::new();

#[derive(Clone, Debug, Default)]
pub struct WarmStatus {
    pub engine_ready: bool,
    pub files_cached_mb: u64,
    pub last_warm: Option<i64>,
    pub note: String,
}

static STATUS: LazyLock<Mutex<WarmStatus>> = LazyLock::new(Default::default);

pub fn status() -> WarmStatus {
    STATUS.lock().clone()
}

/// A fresh pre-fetched ticket for this account, if there is one.
pub fn take_ticket(user_id: u64) -> Option<String> {
    let (t, at) = TICKETS.lock().remove(&user_id)?;
    (now_ms() - at < TICKET_TTL_MS).then_some(t)
}

/// The user is about to launch this account: get a ticket ready.
pub fn prime(user_id: u64) {
    if !settings::settings().warm_start {
        return;
    }
    {
        let mut p = PRIMING.lock();
        let now = now_ms();
        if p.get(&user_id).is_some_and(|t| now - t < TICKET_TTL_MS / 2) {
            return;
        }
        p.insert(user_id, now);
    }
    tokio::spawn(async move {
        let Some(cookie) = ACCOUNTS.cookie_for(user_id) else { return };
        if let Ok(t) = auth::auth_ticket(&cookie).await {
            TICKETS.lock().insert(user_id, (t, now_ms()));
        }
    });
}

/// Start the background warmer (idempotent).
pub fn start() {
    STARTED.call_once(|| {
        tokio::spawn(async {
            let mut n: u64 = 0;
            loop {
                if settings::settings().warm_start {
                    // Every minute: keep TLS connections alive.
                    warm_network().await;
                    // Every 10 minutes (and at start): engine + page cache.
                    // Not under an open game, whose files this writes to.
                    if n % 10 == 0 && crate::instances::list().is_empty() {
                        warm_engine().await;
                        let files = engine_files();
                        let mb = tokio::task::spawn_blocking(move || preload(&files)).await.unwrap_or(0);
                        let mut st = STATUS.lock();
                        st.files_cached_mb = mb / (1024 * 1024);
                        st.last_warm = Some(now_ms());
                    }
                }
                n += 1;
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            }
        });
    });
}

async fn warm_network() {
    for url in [
        "https://auth.roblox.com/",
        "https://gamejoin.roblox.com/",
        "https://clientsettingscdn.roblox.com/v2/client-version/WindowsPlayer",
        "https://thumbnails.roblox.com/",
    ] {
        let _ = crate::http::CLIENT.head(url).send().await;
    }
}

async fn warm_engine() {
    let kind = EngineKind::current();
    let active = settings::state().active_user_id;
    let result = engine::prepare(kind, active, &engine::no_progress()).await;
    let mut st = STATUS.lock();
    match result {
        Ok(_) => {
            st.engine_ready = true;
            st.note = format!("{} is ready", kind.label());
        }
        Err(e) => {
            st.engine_ready = false;
            st.note = e.to_string();
        }
    }
}

/// Files the game process reads at start.
fn engine_files() -> Vec<PathBuf> {
    match EngineKind::current() {
        EngineKind::WindowsPlayer | EngineKind::MacPlayer | EngineKind::MacOnLinux => {
            let Some(v) = settings::state().installed_version else { return vec![] };
            let dir = paths::versions().join(v);
            let mut out = vec![];
            collect_big(&dir, &mut out, 0);
            out
        }
        EngineKind::Droid => {
            let Some(i) = engine::roblox_apk::installed() else { return vec![] };
            let mut out = vec![];
            collect_big(&i.dir(), &mut out, 0);
            out
        }
    }
}

fn collect_big(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 6 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_big(&p, out, depth + 1);
        } else if let Some(ext) = p.extension().and_then(|x| x.to_str()) {
            if matches!(ext.to_ascii_lowercase().as_str(), "exe" | "dll" | "apk" | "so" | "dylib") || p.file_name().is_some_and(|n| n == "RobloxPlayer") {
                out.push(p);
            }
        }
    }
}

/// Pull files into the OS page cache. Returns bytes touched.
fn preload(files: &[PathBuf]) -> u64 {
    let mut total = 0u64;
    for f in files {
        let Ok(file) = std::fs::File::open(f) else { continue };
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        #[cfg(target_os = "linux")]
        unsafe {
            use std::os::fd::AsRawFd;
            libc::posix_fadvise(file.as_raw_fd(), 0, len as libc::off_t, libc::POSIX_FADV_WILLNEED);
        }
        #[cfg(not(target_os = "linux"))]
        {
            use std::io::Read;
            let mut r = std::io::BufReader::with_capacity(1 << 20, file);
            let mut buf = vec![0u8; 1 << 20];
            while matches!(r.read(&mut buf), Ok(n) if n > 0) {}
        }
        total += len;
    }
    total
}
