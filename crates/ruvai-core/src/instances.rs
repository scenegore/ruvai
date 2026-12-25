//! Running clients: launching accounts, following each client's log to know
//! when it joins / leaves / disconnects, and reacting (close-on-leave,
//! auto-reconnect, crash rejoin, Discord status, playtime).
//! Log markers match the ones documented by Bloxstrap/Voidstrap (MIT); the
//! Android client writes the same Roblox log lines.

use crate::accounts::{ACCOUNTS, now_ms};
use crate::engine::{self, EngineKind, LogKind, ProgressFn};
use crate::events::{self, ActivityEvent, ActivityKind, Event};
use crate::launch::{self, Target};
use crate::{auth, discord, playtime, regions, settings};
use anyhow::{Result, anyhow, bail};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::LazyLock;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum Status {
    Starting,
    Menu,
    InGame,
}

/// A client Ruvai started, as the UI sees it.
#[derive(Clone, Debug)]
pub struct Instance {
    pub pid: u32,
    pub user_id: u64,
    pub username: String,
    pub engine: EngineKind,
    pub status: Status,
    pub started_at: i64,
    pub place_id: Option<u64>,
    pub job_id: Option<String>,
    pub joined_at: Option<i64>,
    pub server_ip: Option<String>,
    pub location: Option<String>,
    pub disconnect_reason: Option<u32>,
    /// What it was launched to, for rejoin.
    pub target: Option<Target>,
}

struct Tracked {
    info: Instance,
    log_dir: PathBuf,
    log_kind: LogKind,
    log_file: Option<PathBuf>,
    offset: u64,
    in_game: bool,
    leaving: bool,
    teleporting: bool,
}

#[derive(Default)]
struct Registry {
    tracked: HashMap<u32, Tracked>,
    claimed: HashSet<PathBuf>,
    /// Clients closed on purpose (so their exit isn't a crash).
    expected: HashSet<u32>,
    /// Clients being replaced (server hop / rejoin): no auto-reconnect.
    hopping: HashSet<u32>,
    /// When each account was last rejoined after a crash (ms).
    rejoined_at: HashMap<u64, i64>,
}

/// A rejoined game that crashes again this soon is a crash loop.
const CRASH_LOOP_MS: i64 = 60_000;

/// What to do after a game crashed out of a server.
#[derive(Debug, PartialEq)]
enum AfterCrash {
    Rejoin,
    /// The display went away (Xwayland crashed): rejoining would only meet
    /// the same fate, and can bring it down again.
    DisplayLost,
    /// It crashed again soon after the last rejoin.
    Looping,
}

fn after_crash(code: Option<i32>, last_rejoin: Option<i64>, now: i64) -> AfterCrash {
    if code == Some(engine::droid::DISPLAY_LOST) {
        AfterCrash::DisplayLost
    } else if last_rejoin.is_some_and(|t| now - t < CRASH_LOOP_MS) {
        AfterCrash::Looping
    } else {
        AfterCrash::Rejoin
    }
}

static REG: LazyLock<Mutex<Registry>> = LazyLock::new(Default::default);
static LAST_LAUNCH: Mutex<i64> = Mutex::new(0);
static POLLER: std::sync::Once = std::sync::Once::new();

pub fn list() -> Vec<Instance> {
    let mut v: Vec<Instance> = REG.lock().tracked.values().map(|t| t.info.clone()).collect();
    v.sort_by_key(|i| i.started_at);
    v
}

pub fn get(pid: u32) -> Option<Instance> {
    REG.lock().tracked.get(&pid).map(|t| t.info.clone())
}

pub fn for_user(user_id: u64) -> Vec<Instance> {
    list().into_iter().filter(|i| i.user_id == user_id).collect()
}

pub fn mark_hopping(pid: u32) {
    REG.lock().hopping.insert(pid);
}

pub fn kill(pid: u32) {
    REG.lock().expected.insert(pid);
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if let Some(i) = get(pid).filter(|i| i.engine == EngineKind::MacOnLinux) {
        engine::macrun::close(engine::macrun::profile((i.user_id != 0).then_some(i.user_id)));
        return;
    }
    engine::kill_pid(pid);
}

pub fn kill_all() {
    for i in list() {
        kill(i.pid);
    }
}

#[derive(Clone, Debug, Default)]
pub struct LaunchRequest {
    pub user_id: u64,
    /// Place id, game link, private-server link, or share link. Empty = open the app.
    pub target: String,
    pub job_id: Option<String>,
    pub link_code: Option<String>,
    pub access_code: Option<String>,
    pub follow_user_id: Option<u64>,
}

async fn resolve_target(req: &LaunchRequest) -> Result<Option<Target>> {
    if let Some(u) = req.follow_user_id {
        return Ok(Some(Target::follow(u)));
    }
    if req.target.trim().is_empty() {
        return Ok(None);
    }
    let mut t = if let Some(code) = launch::share_code(&req.target) {
        let (place_id, link_code) = crate::api::games::resolve_share_link(&code).await?;
        Target { place_id, link_code: Some(link_code), ..Default::default() }
    } else {
        launch::parse_target(&req.target, req.job_id.as_deref())?
    };
    if req.link_code.is_some() {
        t.link_code = req.link_code.clone();
    }
    if req.access_code.is_some() {
        t.access_code = req.access_code.clone();
    }
    Ok(Some(t))
}

/// Launch an account into a game (or just the app).
pub async fn launch(req: LaunchRequest, progress: ProgressFn) -> Result<Instance> {
    let target = resolve_target(&req).await?;
    launch_target(req.user_id, target, progress).await
}

pub async fn launch_target(user_id: u64, target: Option<Target>, progress: ProgressFn) -> Result<Instance> {
    let account = ACCOUNTS.get(user_id).ok_or_else(|| anyhow!("That account is not saved in Ruvai."))?;
    let s = settings::settings();
    let kind = EngineKind::current();

    // One client per account on engines with per-account profiles: a second
    // client in the same profile would fight over its files.
    if kind.per_account_profiles() && !for_user(user_id).is_empty() {
        if let Some(existing) = for_user(user_id).first() {
            mark_hopping(existing.pid);
            kill(existing.pid);
            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        }
    }
    if !s.multi_instance && !list().is_empty() {
        for i in list() {
            mark_hopping(i.pid);
            kill(i.pid);
        }
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    }

    // Ticket and engine preparation run side by side: that's most of the
    // time a launch takes.
    let ticket_fut = async {
        // Roblox rejects tickets redeemed too close together from one IP.
        let wait = {
            let mut last = LAST_LAUNCH.lock();
            let now = now_ms();
            let next = (*last + 4000).max(now);
            *last = next;
            next - now
        };
        if wait > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(wait as u64)).await;
        }
        let cookie = ACCOUNTS.cookie_for(user_id).ok_or_else(|| anyhow!("No saved session for this account."))?;
        match crate::warm::take_ticket(user_id) {
            Some(t) => Ok(t),
            None => auth::auth_ticket(&cookie).await,
        }
    };
    let (ticket, prepared) = tokio::join!(ticket_fut, engine::prepare(kind, Some(user_id), &progress));
    let prepared = prepared?;
    let ticket = match ticket {
        Ok(t) => t,
        Err(e) => {
            if e.to_string().contains("signed out") {
                ACCOUNTS.update(user_id, |a| a.valid = false);
                events::emit(Event::AccountsChanged);
            }
            return Err(e);
        }
    };
    let uri = launch::player_uri(&ticket, target.as_ref(), &s.channel);
    let spawned = engine::spawn(&prepared, Some(&uri)).await?;
    let inst = register(spawned, user_id, account.label().to_string(), kind, target);
    ACCOUNTS.update(user_id, |a| a.last_used_at = Some(now_ms()));
    #[cfg(windows)]
    if s.rename_windows {
        rename_window_later(inst.pid, format!("{} — Roblox", account.label()));
    }
    Ok(inst)
}

/// Launch with a URI that came from the browser (roblox-player: / roblox:).
/// The browser already put its own ticket in it.
pub async fn launch_raw_uri(uri: &str, progress: ProgressFn) -> Result<Instance> {
    let lower = uri.to_ascii_lowercase();
    if !lower.starts_with("roblox-player:") && !lower.starts_with("roblox:") {
        bail!("Not a Roblox link.");
    }
    let kind = EngineKind::current();
    let prepared = engine::prepare(kind, None, &progress).await?;
    let spawned = engine::spawn(&prepared, Some(uri)).await?;
    let target = launch::place_from_uri(uri).map(Target::place);
    Ok(register(spawned, 0, "Browser".into(), kind, target))
}

fn register(spawned: engine::Spawned, user_id: u64, username: String, kind: EngineKind, target: Option<Target>) -> Instance {
    let mut child = spawned.child;
    let pid = child.id().unwrap_or(0);
    let info = Instance {
        pid,
        user_id,
        username,
        engine: kind,
        status: Status::Starting,
        started_at: now_ms(),
        place_id: target.as_ref().map(|t| t.place_id).filter(|p| *p > 0),
        job_id: target.as_ref().and_then(|t| t.job_id.clone()),
        joined_at: None,
        server_ip: None,
        location: None,
        disconnect_reason: None,
        target,
    };
    REG.lock().tracked.insert(
        pid,
        Tracked {
            info: info.clone(),
            log_dir: spawned.log_dir,
            log_kind: spawned.log_kind,
            log_file: None,
            offset: 0,
            in_game: false,
            leaving: false,
            teleporting: false,
        },
    );
    ensure_poller();
    events::emit(Event::InstancesChanged);
    tokio::spawn(async move {
        let code = child.wait().await.ok().and_then(exit_code);
        on_exit(pid, code);
    });
    info
}

/// The exit code, or for a client a crash signal ended, 128 + the signal as a
/// shell has it. Other signals are someone closing it, not a crash.
fn exit_code(status: std::process::ExitStatus) -> Option<i32> {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        const CRASHES: [i32; 6] = [libc::SIGSEGV, libc::SIGBUS, libc::SIGILL, libc::SIGFPE, libc::SIGABRT, libc::SIGTRAP];
        if let Some(s) = status.signal() {
            return CRASHES.contains(&s).then_some(128 + s);
        }
    }
    status.code()
}

fn on_exit(pid: u32, code: Option<i32>) {
    let (snapshot, crashed) = {
        let mut r = REG.lock();
        let Some(t) = r.tracked.remove(&pid) else { return };
        if let Some(f) = &t.log_file {
            r.claimed.remove(f);
        }
        let expected = r.expected.remove(&pid);
        let hopping = r.hopping.remove(&pid);
        let crashed = matches!(code, Some(c) if c != 0) && !expected && !hopping && t.in_game && !t.leaving;
        (t.info, crashed)
    };
    playtime::end(pid);
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if snapshot.engine == EngineKind::MacOnLinux {
        engine::macrun::clear_leftovers(&engine::macrun::profile((snapshot.user_id != 0).then_some(snapshot.user_id)));
    }
    events::emit(Event::Activity(ActivityEvent {
        pid,
        user_id: snapshot.user_id,
        kind: ActivityKind::Closed,
        place_id: snapshot.place_id,
        job_id: snapshot.job_id.clone(),
    }));
    events::emit(Event::InstancesChanged);
    update_discord();
    let s = settings::settings();
    if crashed && s.auto_reconnect && s.rejoin_on_crash && snapshot.user_id != 0 {
        if let Some(place) = snapshot.place_id {
            let now = now_ms();
            let last = REG.lock().rejoined_at.get(&snapshot.user_id).copied();
            match after_crash(code, last, now) {
                AfterCrash::DisplayLost => {
                    events::notify("warning", "Roblox closed", "The desktop's display server (Xwayland) crashed, so Ruvai didn't rejoin.".to_string(), None);
                    return;
                }
                AfterCrash::Looping => {
                    events::notify("warning", "Roblox crashed again", format!("It crashed again soon after rejoining, so Ruvai stopped rejoining {}.", snapshot.username), None);
                    REG.lock().rejoined_at.remove(&snapshot.user_id);
                    return;
                }
                AfterCrash::Rejoin => {}
            }
            REG.lock().rejoined_at.insert(snapshot.user_id, now);
            events::notify("warning", "Roblox crashed", format!("Rejoining {} to the game…", snapshot.username), None);
            let job = snapshot.job_id.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                let _ = rejoin(snapshot.user_id, place, job).await;
            });
        }
    }
}

/// Rejoin a place, preferring the same server while it still exists.
pub async fn rejoin(user_id: u64, place_id: u64, job_id: Option<String>) -> Result<Instance> {
    let s = settings::settings();
    let mut target = Target::place(place_id);
    if let (Some(job), Some(cookie)) = (&job_id, ACCOUNTS.cookie_for(user_id)) {
        if !s.smart_rejoin || regions::server_joinable(place_id, job, &cookie).await {
            target.job_id = Some(job.clone());
        }
    }
    launch_target(user_id, Some(target), engine::no_progress()).await
}

#[cfg(windows)]
fn rename_window_later(pid: u32, title: String) {
    std::thread::spawn(move || {
        let start = std::time::Instant::now();
        let mut hits = 0;
        while start.elapsed().as_secs() < 90 && hits < 4 {
            std::thread::sleep(std::time::Duration::from_secs(2));
            if engine::win32::set_title_for_pid(pid, &title) {
                hits += 1; // re-apply a few times; Roblox sets its title late
            }
        }
    });
}

// ── Log following ───────────────────────────────────────────────────────────

fn ensure_poller() {
    POLLER.call_once(|| {
        tokio::spawn(async {
            let mut tick = tokio::time::interval(std::time::Duration::from_millis(1000));
            loop {
                tick.tick().await;
                let pending = tokio::task::spawn_blocking(poll_once).await.unwrap_or_default();
                for a in pending {
                    handle_action(a).await;
                }
            }
        });
    });
}

enum Action {
    Emit(ActivityEvent),
    Kill(u32),
    Reconnect { user_id: u64, place_id: u64, job_id: Option<String> },
    Locate(u32, String),
    Discord,
}

static RE_JOINING: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"! Joining game '([0-9a-fA-F-]{36})' place (\d+)(?: at ([0-9.]+))?").unwrap());
static RE_UDMUX: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"UDMUX Address = ([0-9.]+), Port = \d+ \| RCC Server Address = ([0-9.]+)").unwrap());
static RE_REASON: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(?i)(?:Disconnection Notification\. Reason|disconnect with reason)[:=]?\s*(\d+)").unwrap());
static RE_JOINED: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"\[FLog::Network\] serverId:|\[FLog::GameJoinLoadTime\] Report game_join_loadtime|onGameLoaded\(\)").unwrap()
});
const LEFT: &str = "[FLog::SingleSurfaceApp] leaveUGCGameInternal";
const DISCONNECTED: &str = "[FLog::Network] Time to disconnect replication data:";
/// The Android client's disconnect line.
const DISCONNECTED_ANDROID: &str = "[DFLog::NetworkClient] Client:Disconnect";
const TELEPORT: &str = "doTeleport: joinScriptUrl";

/// Give each new client the oldest unclaimed log created after it launched.
fn assign_logs(r: &mut Registry) {
    let mut waiting: Vec<u32> = r.tracked.iter().filter(|(_, t)| t.log_file.is_none()).map(|(p, _)| *p).collect();
    waiting.sort_by_key(|p| r.tracked[p].info.started_at);
    for pid in waiting {
        let (dir, kind, started) = {
            let t = &r.tracked[&pid];
            (t.log_dir.clone(), t.log_kind, t.info.started_at)
        };
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut files: Vec<(PathBuf, i64)> = rd
            .flatten()
            .filter(|e| kind.matches(&e.file_name().to_string_lossy()))
            .filter_map(|e| {
                let m = e.metadata().ok()?;
                let t = m.created().or_else(|_| m.modified()).ok()?;
                let ms = t.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
                Some((e.path(), ms))
            })
            .filter(|(p, t)| *t >= started - 2000 && !r.claimed.contains(p))
            .collect();
        files.sort_by_key(|(_, t)| *t);
        if let Some((f, _)) = files.into_iter().next() {
            r.claimed.insert(f.clone());
            r.tracked.get_mut(&pid).unwrap().log_file = Some(f);
        }
    }
}

fn read_new(t: &mut Tracked) -> Vec<String> {
    let Some(path) = &t.log_file else { return vec![] };
    let Ok(mut f) = std::fs::File::open(path) else { return vec![] };
    let Ok(len) = f.metadata().map(|m| m.len()) else { return vec![] };
    if len <= t.offset {
        return vec![];
    }
    let mut buf = Vec::with_capacity((len - t.offset) as usize);
    if f.seek(SeekFrom::Start(t.offset)).is_err() || f.take(len - t.offset).read_to_end(&mut buf).is_err() {
        return vec![];
    }
    let Some(last_nl) = buf.iter().rposition(|&b| b == b'\n') else { return vec![] };
    t.offset += last_nl as u64 + 1;
    String::from_utf8_lossy(&buf[..last_nl]).lines().map(str::to_string).collect()
}

fn poll_once() -> Vec<Action> {
    let s = settings::settings();
    let mut r = REG.lock();
    assign_logs(&mut r);
    let mut actions = vec![];
    let pids: Vec<u32> = r.tracked.keys().copied().collect();
    for pid in pids {
        let hopping = r.hopping.contains(&pid);
        let t = r.tracked.get_mut(&pid).unwrap();
        for line in read_new(t) {
            handle_line(t, &line, &s, hopping, &mut actions);
        }
    }
    actions
}

fn handle_line(t: &mut Tracked, line: &str, s: &settings::Settings, hopping: bool, out: &mut Vec<Action>) {
    let pid = t.info.pid;
    let ev = |t: &Tracked, kind: ActivityKind| ActivityEvent {
        pid,
        user_id: t.info.user_id,
        kind,
        place_id: t.info.place_id,
        job_id: t.info.job_id.clone(),
    };
    if let Some(c) = RE_JOINING.captures(line) {
        t.info.job_id = Some(c[1].to_string());
        t.info.place_id = c[2].parse().ok();
        t.info.server_ip = c.get(3).map(|m| m.as_str().to_string()).filter(|ip| !regions::is_private_ip(ip));
        t.leaving = false;
        return;
    }
    if let Some(c) = RE_REASON.captures(line) {
        t.info.disconnect_reason = c[1].parse().ok();
        return;
    }
    if let Some(c) = RE_UDMUX.captures(line) {
        if let Some(ip) = [&c[1], &c[2]].into_iter().find(|ip| !regions::is_private_ip(ip)) {
            t.info.server_ip = Some(ip.to_string());
            out.push(Action::Locate(pid, ip.to_string()));
        }
        return;
    }
    if line.contains(TELEPORT) {
        t.teleporting = true;
        return;
    }
    if !t.in_game && t.info.place_id.is_some() && RE_JOINED.is_match(line) {
        t.in_game = true;
        t.teleporting = false;
        t.info.status = Status::InGame;
        t.info.joined_at = Some(t.info.joined_at.unwrap_or_else(now_ms));
        playtime::start(pid, t.info.user_id, t.info.place_id.unwrap(), t.info.job_id.clone(), t.info.server_ip.clone());
        out.push(Action::Emit(ev(t, ActivityKind::Joined)));
        out.push(Action::Discord);
        return;
    }
    if line.contains(LEFT) {
        t.leaving = true;
        t.in_game = false;
        t.info.status = Status::Menu;
        t.info.joined_at = None;
        playtime::end(pid);
        out.push(Action::Emit(ev(t, ActivityKind::Left)));
        out.push(Action::Discord);
        if s.close_on_leave {
            out.push(Action::Kill(pid));
        }
        return;
    }
    if line.contains(DISCONNECTED) || (t.log_kind == LogKind::Droid && line.contains(DISCONNECTED_ANDROID) && t.in_game) {
        if t.teleporting {
            return; // teleports disconnect then join again
        }
        let was_leaving = t.leaving;
        t.in_game = false;
        t.info.status = Status::Menu;
        playtime::end(pid);
        if was_leaving {
            return;
        }
        out.push(Action::Emit(ev(t, ActivityKind::Disconnected)));
        out.push(Action::Discord);
        if s.auto_reconnect && !hopping && t.info.user_id != 0 {
            if let Some(place_id) = t.info.place_id {
                out.push(Action::Kill(pid));
                out.push(Action::Reconnect { user_id: t.info.user_id, place_id, job_id: t.info.job_id.clone() });
            }
        }
    }
}

async fn handle_action(a: Action) {
    match a {
        Action::Emit(e) => {
            events::emit(Event::Activity(e));
            events::emit(Event::InstancesChanged);
        }
        Action::Kill(pid) => {
            kill(pid);
            if settings::settings().close_on_leave {
                events::emit(Event::ShowWindow);
            }
        }
        Action::Reconnect { user_id, place_id, job_id } => {
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                if let Err(e) = rejoin(user_id, place_id, job_id).await {
                    events::notify("error", "Couldn't reconnect", e.to_string(), None);
                }
            });
        }
        Action::Locate(pid, ip) => {
            tokio::spawn(async move {
                if let Some(loc) = regions::location_for(&ip).await {
                    if let Some(t) = REG.lock().tracked.get_mut(&pid) {
                        t.info.location = Some(loc.label());
                    }
                    events::emit(Event::InstancesChanged);
                }
            });
        }
        Action::Discord => update_discord(),
    }
}

/// Show the most recently joined game on Discord.
pub fn update_discord() {
    let s = settings::settings();
    let app_id = if s.discord_client_id.is_empty() { discord::DEFAULT_APP_ID.to_string() } else { s.discord_client_id.clone() };
    let all = list();
    let current = all.iter().filter(|i| i.status == Status::InGame && i.place_id.is_some()).max_by_key(|i| i.joined_at).cloned();
    let count = all.len();
    tokio::spawn(async move {
        let presence = match (s.discord_rpc, current) {
            (true, Some(cur)) => {
                let meta = crate::api::games::place_meta(cur.place_id.unwrap()).await.ok();
                Some(discord::Presence {
                    details: Some(meta.as_ref().map(|m| m.name.clone()).unwrap_or_else(|| "In a Roblox experience".into())),
                    state: if count > 1 {
                        Some(format!("{count} clients open"))
                    } else if cur.user_id != 0 {
                        Some(format!("as {}", cur.username))
                    } else {
                        None
                    },
                    start: cur.joined_at,
                    large_image: meta.as_ref().and_then(|m| m.icon.clone()),
                    large_text: meta.map(|m| m.name),
                    buttons: vec![("View game".into(), format!("https://www.roblox.com/games/{}", cur.place_id.unwrap()))],
                })
            }
            _ => None,
        };
        let _ = tokio::task::spawn_blocking(move || discord::set(&app_id, presence)).await;
    });
}

#[cfg(test)]
mod crash_tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_crash_signal_is_a_crash_and_being_closed_is_not() {
        use std::os::unix::process::ExitStatusExt;
        let ended = |raw| exit_code(std::process::ExitStatus::from_raw(raw));
        assert_eq!(ended(libc::SIGSEGV), Some(139));
        assert_eq!(ended(libc::SIGTERM), None);
        assert_eq!(ended(1 << 8), Some(1));
        assert_eq!(ended(0), Some(0));
    }

    #[test]
    fn rejoins_unless_the_display_died_or_it_keeps_crashing() {
        let now = 1_000_000;
        assert_eq!(after_crash(Some(1), None, now), AfterCrash::Rejoin);
        assert_eq!(after_crash(Some(1), Some(now - CRASH_LOOP_MS - 1), now), AfterCrash::Rejoin);
        assert_eq!(after_crash(Some(1), Some(now - 10_000), now), AfterCrash::Looping);
        assert_eq!(after_crash(Some(engine::droid::DISPLAY_LOST), None, now), AfterCrash::DisplayLost);
    }
}
