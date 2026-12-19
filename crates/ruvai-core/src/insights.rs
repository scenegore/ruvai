//! Friend activity feed and "played with", built from the friend presence
//! polled once a minute. Stored in insights.json (same shape as Kuro's).

use crate::api::social::{Friend, Presence};
use crate::store::JsonFile;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct FeedEntry {
    pub user_id: u64,
    pub display_name: String,
    pub username: String,
    pub headshot: Option<String>,
    pub game: String,
    pub place_id: Option<u64>,
    pub universe_id: Option<u64>,
    pub at: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Together {
    pub user_id: u64,
    pub username: String,
    pub display_name: String,
    pub headshot: Option<String>,
    pub place_id: Option<u64>,
    pub universe_id: Option<u64>,
    pub last_seen: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Store {
    feed: Vec<FeedEntry>,
    together: Vec<Together>,
}

static STORE: JsonFile<Store> = JsonFile::new(|| crate::paths::root().join("insights.json"));
static LAST_GAME: LazyLock<parking_lot::Mutex<HashMap<u64, String>>> = LazyLock::new(Default::default);

const FEED_MAX: usize = 600;
const FEED_DAYS: i64 = 14;

/// Call with each friend poll.
pub fn record_friends(friends: &[Friend]) {
    let now = crate::accounts::now_ms();
    let my_servers: Vec<String> = crate::instances::list().into_iter().filter_map(|i| i.job_id).collect();
    let mut s = STORE.get();
    let mut changed = false;
    let mut last = LAST_GAME.lock();
    for f in friends {
        let game = if f.info.presence == Presence::InGame {
            if f.info.last_location.is_empty() { "a Roblox experience".to_string() } else { f.info.last_location.clone() }
        } else {
            String::new()
        };
        let prev = last.insert(f.user_id, game.clone());
        if !game.is_empty() && prev.is_some_and(|p| p != game) {
            s.feed.insert(
                0,
                FeedEntry {
                    user_id: f.user_id,
                    display_name: f.display_name.clone(),
                    username: f.username.clone(),
                    headshot: f.headshot.clone(),
                    game,
                    place_id: f.info.place_id,
                    universe_id: f.info.universe_id,
                    at: now,
                },
            );
            changed = true;
        }
        if let Some(job) = &f.info.game_id {
            if my_servers.contains(job) {
                let entry = Together {
                    user_id: f.user_id,
                    username: f.username.clone(),
                    display_name: f.display_name.clone(),
                    headshot: f.headshot.clone(),
                    place_id: f.info.place_id,
                    universe_id: f.info.universe_id,
                    last_seen: now,
                };
                let key = f.info.universe_id.or(f.info.place_id);
                match s.together.iter_mut().find(|t| t.user_id == f.user_id && t.universe_id.or(t.place_id) == key) {
                    Some(t) => *t = entry,
                    None => s.together.push(entry),
                }
                changed = true;
            }
        }
    }
    if changed {
        let cutoff = now - FEED_DAYS * 86_400_000;
        s.feed.retain(|e| e.at > cutoff);
        s.feed.truncate(FEED_MAX);
        STORE.set(s);
    }
}

pub fn feed() -> Vec<FeedEntry> {
    STORE.get().feed
}

#[derive(Clone, Debug)]
pub struct PopularRank {
    pub universe_id: u64,
    /// (user id, display name, headshot)
    pub friends: Vec<(u64, String, Option<String>)>,
    pub playing_now: usize,
}

/// Games ranked by how many different friends played them in the last two
/// weeks, boosted by friends in them right now.
pub fn friends_popular(now: &[Friend]) -> Vec<PopularRank> {
    let mut by: Vec<PopularRank> = vec![];
    let mut add = |uid: Option<u64>, f: (u64, String, Option<String>), live: bool| {
        let Some(u) = uid else { return };
        let g = match by.iter_mut().position(|g| g.universe_id == u) {
            Some(i) => &mut by[i],
            None => {
                by.push(PopularRank { universe_id: u, friends: vec![], playing_now: 0 });
                by.last_mut().unwrap()
            }
        };
        if !g.friends.iter().any(|x| x.0 == f.0) {
            g.friends.push(f);
        }
        if live {
            g.playing_now += 1;
        }
    };
    for e in feed() {
        add(e.universe_id, (e.user_id, e.display_name, e.headshot), false);
    }
    for f in now.iter().filter(|f| f.info.presence == Presence::InGame) {
        add(f.info.universe_id, (f.user_id, f.display_name.clone(), f.headshot.clone()), true);
    }
    by.retain(|g| g.friends.len() >= 2 || g.playing_now > 0);
    by.sort_by_key(|g| std::cmp::Reverse(g.friends.len() + g.playing_now * 2));
    by.truncate(16);
    by
}

/// user id → last time you shared a server, across all games.
pub fn last_together() -> HashMap<u64, i64> {
    let mut out = HashMap::new();
    for t in STORE.get().together {
        let e = out.entry(t.user_id).or_insert(0);
        *e = (*e).max(t.last_seen);
    }
    out
}

pub fn played_with(universe_id: u64, place_id: u64) -> Vec<Together> {
    let mut v: Vec<Together> = STORE.get().together.into_iter().filter(|t| t.universe_id == Some(universe_id) || t.place_id == Some(place_id)).collect();
    v.sort_by_key(|t| std::cmp::Reverse(t.last_seen));
    v
}

pub fn played_together() -> Vec<Together> {
    let mut v = STORE.get().together;
    v.sort_by_key(|t| std::cmp::Reverse(t.last_seen));
    v
}
