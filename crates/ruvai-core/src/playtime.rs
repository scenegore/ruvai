//! Playtime: one session per stretch a client spends inside a game.
//! File format matches Kuro's playtime.json, so Kuro history imports as is.

use crate::accounts::now_ms;
use crate::paths;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub user_id: u64,
    pub place_id: u64,
    pub start: i64,
    pub end: i64,
    #[serde(default)]
    pub job_id: Option<String>,
    #[serde(default)]
    pub ip: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GameMeta {
    pub name: String,
    pub universe_id: Option<u64>,
    pub icon: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Store {
    pub sessions: Vec<Session>,
    pub games: BTreeMap<String, GameMeta>,
}

static STORE: Mutex<Option<Store>> = Mutex::new(None);
static OPEN: Mutex<Option<HashMap<u32, Session>>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Store) -> R) -> R {
    let mut g = STORE.lock();
    if g.is_none() {
        *g = Some(crate::store::read_json(&paths::playtime()).unwrap_or_default());
    }
    f(g.as_mut().unwrap())
}

fn save(s: &Store) {
    if let Ok(b) = serde_json::to_vec(s) {
        let _ = crate::store::write_atomic(&paths::playtime(), &b);
    }
}

pub fn start(pid: u32, user_id: u64, place_id: u64, job_id: Option<String>, ip: Option<String>) {
    end(pid);
    OPEN.lock().get_or_insert_with(HashMap::new).insert(
        pid,
        Session { user_id, place_id, start: now_ms(), end: 0, job_id, ip },
    );
}

pub fn end(pid: u32) {
    let Some(mut s) = OPEN.lock().get_or_insert_with(HashMap::new).remove(&pid) else { return };
    s.end = now_ms();
    if s.end - s.start < 10_000 {
        return; // ignore blips
    }
    with(|st| {
        st.sessions.push(s);
        save(st);
    });
}

pub fn flush() {
    let pids: Vec<u32> = OPEN.lock().get_or_insert_with(HashMap::new).keys().copied().collect();
    for p in pids {
        end(p);
    }
}

/// All sessions including ones still in progress, most recent first.
pub fn sessions() -> Vec<Session> {
    let now = now_ms();
    let mut all = with(|st| st.sessions.clone());
    all.extend(OPEN.lock().get_or_insert_with(HashMap::new).values().map(|o| Session { end: now, ..o.clone() }));
    all.sort_by_key(|s| std::cmp::Reverse(s.start));
    all
}

pub fn game_meta(place_id: u64) -> Option<GameMeta> {
    with(|st| st.games.get(&place_id.to_string()).cloned())
}

pub fn set_game_meta(place_id: u64, meta: GameMeta) {
    with(|st| {
        st.games.insert(place_id.to_string(), meta);
        save(st);
    })
}

pub fn raw_json() -> Option<String> {
    with(|st| serde_json::to_string(st).ok())
}

pub fn replace_from_json(text: &str) -> bool {
    match serde_json::from_str::<Store>(text) {
        Ok(s) => {
            with(|st| {
                *st = s;
                save(st);
            });
            true
        }
        Err(_) => false,
    }
}

#[derive(Clone, Debug, Default)]
pub struct GameTotal {
    pub place_id: u64,
    pub ms: i64,
    pub sessions: usize,
    pub last: i64,
}

/// Total time per game between two timestamps.
pub fn totals_between(from: i64, to: i64) -> Vec<GameTotal> {
    let mut map: HashMap<u64, GameTotal> = HashMap::new();
    for s in sessions() {
        let (a, b) = (s.start.max(from), s.end.min(to));
        if b <= a {
            continue;
        }
        let e = map.entry(s.place_id).or_insert(GameTotal { place_id: s.place_id, ..Default::default() });
        e.ms += b - a;
        e.sessions += 1;
        e.last = e.last.max(s.end);
    }
    let mut v: Vec<GameTotal> = map.into_values().collect();
    v.sort_by_key(|g| std::cmp::Reverse(g.ms));
    v
}

#[derive(Clone, Debug, Default)]
pub struct Recap {
    pub year: i32,
    pub total_ms: i64,
    pub sessions: usize,
    pub days_played: usize,
    pub top_games: Vec<GameTotal>,
    pub by_month: [i64; 12],
    pub by_weekday: [i64; 7],
    pub by_hour: [i64; 24],
    pub longest: Option<Session>,
    pub top_account: Option<(u64, i64)>,
}

pub fn recap(year: i32) -> Recap {
    use chrono::{Datelike, Local, TimeZone, Timelike};
    let from = Local.with_ymd_and_hms(year, 1, 1, 0, 0, 0).single().map(|d| d.timestamp_millis()).unwrap_or(0);
    let to = Local.with_ymd_and_hms(year + 1, 1, 1, 0, 0, 0).single().map(|d| d.timestamp_millis()).unwrap_or(i64::MAX);
    let mut r = Recap { year, ..Default::default() };
    let mut days = std::collections::HashSet::new();
    let mut per_account: HashMap<u64, i64> = HashMap::new();
    for s in sessions().into_iter().filter(|s| s.start >= from && s.start < to) {
        let ms = s.end - s.start;
        r.total_ms += ms;
        r.sessions += 1;
        if let Some(d) = Local.timestamp_millis_opt(s.start).single() {
            days.insert(d.ordinal());
            r.by_month[d.month0() as usize] += ms;
            r.by_weekday[d.weekday().num_days_from_monday() as usize] += ms;
            r.by_hour[d.hour() as usize] += ms;
        }
        *per_account.entry(s.user_id).or_default() += ms;
        if r.longest.as_ref().is_none_or(|l| l.end - l.start < ms) {
            r.longest = Some(s.clone());
        }
    }
    r.days_played = days.len();
    r.top_games = totals_between(from, to).into_iter().take(10).collect();
    r.top_account = per_account.into_iter().max_by_key(|(_, ms)| *ms);
    r
}

pub fn years() -> Vec<i32> {
    use chrono::{Datelike, Local, TimeZone};
    let mut y: Vec<i32> =
        sessions().iter().filter_map(|s| Local.timestamp_millis_opt(s.start).single().map(|d| d.year())).collect();
    y.sort_unstable();
    y.dedup();
    y.reverse();
    y
}

/// Fetch names and icons for places that don't have them yet.
pub async fn ensure_meta(place_ids: Vec<u64>) -> anyhow::Result<()> {
    for id in place_ids.into_iter().filter(|id| *id > 0 && game_meta(*id).is_none()).take(60) {
        let _ = crate::api::games::place_meta(id).await;
    }
    Ok(())
}
