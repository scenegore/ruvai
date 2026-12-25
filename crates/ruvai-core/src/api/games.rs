//! Games: home rows, discover, search, details, servers, private servers.

use super::{Thumb, active, active_cookie, arr, i, ids_csv, opt_s, opt_u, s, thumbnails, u};
use crate::http::{self, enc};
use anyhow::{Result, anyhow, bail};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct GameCard {
    pub universe_id: u64,
    pub place_id: u64,
    pub name: String,
    pub player_count: Option<u64>,
    pub up_votes: Option<u64>,
    pub down_votes: Option<u64>,
    pub icon: Option<String>,
    pub genre: Option<String>,
}

impl GameCard {
    pub fn rating(&self) -> Option<u32> {
        let (up, down) = (self.up_votes?, self.down_votes?);
        (up + down > 0).then(|| ((up as f64 / (up + down) as f64) * 100.0).round() as u32)
    }
}

fn to_card(g: &Value, universe_id: u64) -> GameCard {
    GameCard {
        universe_id,
        place_id: opt_u(&g["rootPlaceId"]).or_else(|| opt_u(&g["placeId"])).unwrap_or(0),
        name: s(&g["name"]),
        player_count: opt_u(&g["playerCount"]).or_else(|| opt_u(&g["playing"])),
        up_votes: opt_u(&g["totalUpVotes"]),
        down_votes: opt_u(&g["totalDownVotes"]),
        icon: None,
        genre: None,
    }
}

async fn with_icons(mut cards: Vec<GameCard>) -> Vec<GameCard> {
    let ids: Vec<u64> = cards.iter().map(|c| c.universe_id).collect();
    let icons = thumbnails(Thumb::GameIcon, &ids, "150x150").await;
    for c in &mut cards {
        c.icon = icons.get(&c.universe_id).cloned();
    }
    cards
}

async fn resolve_root_places(mut cards: Vec<GameCard>) -> Vec<GameCard> {
    let need: Vec<u64> = cards.iter().filter(|c| c.place_id == 0).map(|c| c.universe_id).collect();
    if need.is_empty() {
        return cards;
    }
    let mut map = HashMap::new();
    for g in need.chunks(50) {
        if let Ok(v) = http::get::<Value>(format!("https://games.roblox.com/v1/games?universeIds={}", ids_csv(g)), None).await {
            for x in arr(&v["data"]) {
                map.insert(u(&x["id"]), u(&x["rootPlaceId"]));
            }
        }
    }
    for c in &mut cards {
        if c.place_id == 0 {
            c.place_id = map.get(&c.universe_id).copied().unwrap_or(0);
        }
    }
    cards
}

#[derive(Clone, Debug, Default)]
pub struct HomeRows {
    pub recent: Vec<GameCard>,
    pub favorites: Vec<GameCard>,
    pub recommended: Vec<GameCard>,
}

/// "Continue", "Favorites" and "Recommended" rows from the signed-in Home feed.
pub async fn home_games() -> Result<HomeRows> {
    let (_, cookie) = active()?;
    let res: Value = http::post(
        "https://apis.roblox.com/discovery-api/omni-recommendation",
        Some(&cookie),
        json!({
            "pageType": "Home", "sessionId": *super::SESSION_ID,
            "supportedTreatmentTypes": ["SortlessGrid"], "sduiTreatmentTypes": [],
            "cpuCores": 8, "maxResolution": "1920x1080"
        }),
    )
    .await?;
    let meta = &res["contentMetadata"]["Game"];
    let row = |topic_id: u64, pattern: &str| -> Vec<GameCard> {
        let re = regex::Regex::new(&format!("(?i){pattern}")).unwrap();
        let sorts = arr(&res["sorts"]);
        let sort = sorts.iter().find(|x| u(&x["topicId"]) == topic_id).or_else(|| sorts.iter().find(|x| re.is_match(&s(&x["topic"]))));
        sort.map(|x| arr(&x["recommendationList"]))
            .unwrap_or(&[])
            .iter()
            .filter(|r| r["contentType"] == "Game")
            .filter_map(|r| {
                let id = u(&r["contentId"]);
                let g = meta.get(id.to_string())?;
                Some(to_card(g, id))
            })
            .collect()
    };
    let recent = row(100000003, "continue|recent");
    let favorites = row(100000001, "favorite");
    let seen: std::collections::HashSet<u64> = recent.iter().chain(&favorites).map(|g| g.universe_id).collect();
    let recommended: Vec<GameCard> =
        row(100000000, "recommended").into_iter().filter(|g| !seen.contains(&g.universe_id)).take(24).collect();
    let (a, b) = (recent.len(), recent.len() + favorites.len());
    let all = with_icons(resolve_root_places([recent, favorites, recommended].concat()).await).await;
    Ok(HomeRows { recent: all[..a].to_vec(), favorites: all[a..b].to_vec(), recommended: all[b..].to_vec() })
}

/// Cards for universe ids, in the given order.
pub async fn game_cards(universe_ids: &[u64]) -> Result<Vec<GameCard>> {
    let mut by_id = HashMap::new();
    for g in universe_ids.chunks(50) {
        if let Ok(v) = http::get::<Value>(format!("https://games.roblox.com/v1/games?universeIds={}", ids_csv(g)), None).await {
            for x in arr(&v["data"]) {
                let id = u(&x["id"]);
                by_id.insert(id, to_card(x, id));
            }
        }
    }
    Ok(with_icons(universe_ids.iter().filter_map(|id| by_id.remove(id)).collect()).await)
}

/// Just the live numbers (players, likes) for many games: two light
/// requests per 50 games, no icons. Cards carry only those fields.
pub async fn game_counts(universe_ids: &[u64]) -> Result<Vec<GameCard>> {
    let mut by_id: HashMap<u64, GameCard> = HashMap::new();
    for g in universe_ids.chunks(50) {
        let csv = ids_csv(g);
        let (info, votes) = tokio::join!(
            http::get::<Value>(format!("https://games.roblox.com/v1/games?universeIds={csv}"), None),
            http::get::<Value>(format!("https://games.roblox.com/v1/games/votes?universeIds={csv}"), None),
        );
        for x in info.iter().flat_map(|v| arr(&v["data"])) {
            let id = u(&x["id"]);
            by_id.entry(id).or_insert_with(|| GameCard { universe_id: id, ..Default::default() }).player_count = opt_u(&x["playing"]);
        }
        for x in votes.iter().flat_map(|v| arr(&v["data"])) {
            let id = u(&x["id"]);
            let c = by_id.entry(id).or_insert_with(|| GameCard { universe_id: id, ..Default::default() });
            c.up_votes = opt_u(&x["upVotes"]);
            c.down_votes = opt_u(&x["downVotes"]);
        }
    }
    if by_id.is_empty() && !universe_ids.is_empty() {
        anyhow::bail!("couldn't get game counts");
    }
    Ok(by_id.into_values().collect())
}

static GENRES: LazyLock<Mutex<HashMap<u64, Option<String>>>> = LazyLock::new(Default::default);

async fn fill_genres(cards: &mut [GameCard]) {
    let need: Vec<u64> = {
        let g = GENRES.lock();
        let mut v: Vec<u64> = cards.iter().map(|c| c.universe_id).filter(|id| !g.contains_key(id)).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    for group in need.chunks(50) {
        if let Ok(v) = http::get::<Value>(format!("https://games.roblox.com/v1/games?universeIds={}", ids_csv(group)), None).await {
            let mut g = GENRES.lock();
            for x in arr(&v["data"]) {
                let old = opt_s(&x["genre"]).filter(|g| g != "All");
                g.insert(u(&x["id"]), opt_s(&x["genre_l1"]).or(old));
            }
        }
    }
    let g = GENRES.lock();
    for c in cards {
        c.genre = g.get(&c.universe_id).cloned().flatten();
    }
}

#[derive(Clone, Debug, Default)]
pub struct DiscoverSort {
    pub id: String,
    pub title: String,
    pub games: Vec<GameCard>,
}

pub async fn discover_sorts() -> Result<Vec<DiscoverSort>> {
    let mut sorts: Vec<DiscoverSort> = vec![];
    let mut token = String::new();
    for page in 0..3 {
        let url = format!(
            "https://apis.roblox.com/explore-api/v1/get-sorts?sessionId={}{}",
            *super::SESSION_ID,
            if token.is_empty() { String::new() } else { format!("&sortsPageToken={}", enc(&token)) }
        );
        let res: Value = match http::get(&url, active_cookie().as_deref()).await {
            Ok(v) => v,
            Err(e) if page == 0 => return Err(e),
            Err(_) => break,
        };
        for x in arr(&res["sorts"]) {
            let id = s(&x["sortId"]);
            if x["contentType"] != "Games" || arr(&x["games"]).is_empty() || sorts.iter().any(|y| y.id == id) {
                continue;
            }
            let games = arr(&x["games"]).iter().take(24).map(|g| to_card(g, u(&g["universeId"]))).collect();
            sorts.push(DiscoverSort { id, title: s(&x["sortDisplayName"]), games });
        }
        token = s(&res["nextSortsPageToken"]);
        if token.is_empty() {
            break;
        }
    }
    let all: Vec<u64> = sorts.iter().flat_map(|x| x.games.iter().map(|g| g.universe_id)).collect();
    let icons = thumbnails(Thumb::GameIcon, &all, "150x150").await;
    for x in &mut sorts {
        for g in &mut x.games {
            g.icon = icons.get(&g.universe_id).cloned();
        }
        fill_genres(&mut x.games).await;
    }
    Ok(sorts)
}

pub async fn search_games(query: &str) -> Result<Vec<GameCard>> {
    let url = format!(
        "https://apis.roblox.com/search-api/omni-search?searchQuery={}&sessionId={}&pageType=all",
        enc(query),
        *super::SESSION_ID
    );
    let res: Value = http::get(&url, active_cookie().as_deref()).await?;
    let cards: Vec<GameCard> = arr(&res["searchResults"])
        .iter()
        .filter(|g| g["contentGroupType"] == "Game")
        .flat_map(|g| arr(&g["contents"]).iter())
        .take(40)
        .map(|g| to_card(g, u(&g["universeId"])))
        .collect();
    let mut cards = with_icons(resolve_root_places(cards).await).await;
    fill_genres(&mut cards).await;
    Ok(cards)
}

#[derive(Clone, Debug, Default)]
pub struct GameDetails {
    pub universe_id: u64,
    pub place_id: u64,
    pub name: String,
    pub description: String,
    pub creator_name: String,
    pub player_count: u64,
    pub visits: u64,
    pub max_players: u64,
    pub favorited_count: u64,
    pub genre: String,
    pub updated: String,
    pub created: String,
    pub up_votes: Option<u64>,
    pub down_votes: Option<u64>,
    pub icon: Option<String>,
    pub thumbnails: Vec<String>,
    pub is_favorited: Option<bool>,
}

pub async fn game_details(universe_id: u64) -> Result<GameDetails> {
    let (res, votes, icon) = tokio::join!(
        http::get::<Value>(format!("https://games.roblox.com/v1/games?universeIds={universe_id}"), None),
        http::get::<Value>(format!("https://games.roblox.com/v1/games/votes?universeIds={universe_id}"), None),
        super::thumb(Thumb::GameIcon, universe_id, "512x512"),
    );
    let res = res?;
    let g = res["data"].get(0).ok_or_else(|| anyhow!("Experience not found."))?;
    let votes = votes.unwrap_or_default();
    let v0 = &votes["data"][0];
    let mut d = GameDetails {
        universe_id,
        place_id: u(&g["rootPlaceId"]),
        name: s(&g["name"]),
        description: s(&g["description"]),
        creator_name: s(&g["creator"]["name"]),
        player_count: u(&g["playing"]),
        visits: u(&g["visits"]),
        max_players: u(&g["maxPlayers"]),
        favorited_count: u(&g["favoritedCount"]),
        genre: s(&g["genre"]),
        updated: s(&g["updated"]),
        created: s(&g["created"]),
        up_votes: opt_u(&v0["upVotes"]),
        down_votes: opt_u(&v0["downVotes"]),
        icon,
        ..Default::default()
    };
    if let Ok(t) = http::get::<Value>(
        &format!("https://thumbnails.roblox.com/v1/games/multiget/thumbnails?universeIds={universe_id}&countPerUniverse=6&size=768x432&format=Webp"),
        None,
    )
    .await
    {
        d.thumbnails = arr(&t["data"][0]["thumbnails"]).iter().filter_map(|x| opt_s(&x["imageUrl"])).collect();
    }
    if let Some(c) = active_cookie() {
        if let Ok(f) = http::get::<Value>(format!("https://games.roblox.com/v1/games/{universe_id}/favorites"), Some(&c)).await {
            d.is_favorited = f["isFavorited"].as_bool();
        }
    }
    Ok(d)
}

pub async fn set_favorite(universe_id: u64, on: bool) -> Result<()> {
    let (_, cookie) = active()?;
    http::post_ok(&format!("https://games.roblox.com/v1/games/{universe_id}/favorites"), Some(&cookie), Some(json!({ "isFavorited": on }))).await
}

static UNIVERSES: LazyLock<Mutex<HashMap<u64, u64>>> = LazyLock::new(Default::default);

pub async fn universe_for_place(place_id: u64) -> Result<u64> {
    if let Some(u) = UNIVERSES.lock().get(&place_id) {
        return Ok(*u);
    }
    let v: Value = http::get(format!("https://apis.roblox.com/universes/v1/places/{place_id}/universe"), None).await?;
    let id = u(&v["universeId"]);
    if id == 0 {
        bail!("Unknown place.");
    }
    UNIVERSES.lock().insert(place_id, id);
    Ok(id)
}

/// Name and icon for a place (cached in playtime.json).
pub async fn place_meta(place_id: u64) -> Result<crate::playtime::GameMeta> {
    if let Some(m) = crate::playtime::game_meta(place_id) {
        return Ok(m);
    }
    let universe = universe_for_place(place_id).await?;
    let cards = game_cards(&[universe]).await?;
    let c = cards.into_iter().next().ok_or_else(|| anyhow!("Unknown game."))?;
    let meta = crate::playtime::GameMeta { name: c.name, universe_id: Some(universe), icon: c.icon };
    crate::playtime::set_game_meta(place_id, meta.clone());
    Ok(meta)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ServerEntry {
    pub id: String,
    pub playing: u64,
    pub max_players: u64,
    pub ping: Option<u64>,
    pub fps: Option<f64>,
}

pub async fn servers(place_id: u64, cursor: Option<&str>, ascending: bool, include_full: bool) -> Result<(Vec<ServerEntry>, Option<String>)> {
    let url = format!(
        "https://games.roblox.com/v1/games/{place_id}/servers/Public?limit=100&sortOrder={}&excludeFullGames={}{}",
        if ascending { "Asc" } else { "Desc" },
        !include_full,
        cursor.map(|c| format!("&cursor={}", enc(c))).unwrap_or_default()
    );
    let cookie = active_cookie();
    let mut attempt = 0;
    let res: Value = loop {
        match http::get(&url, cookie.as_deref()).await {
            Ok(v) => break v,
            Err(e) if http::status_of(&e) == Some(429) && attempt < 2 => {
                tokio::time::sleep(std::time::Duration::from_millis(1000 << attempt)).await;
                attempt += 1;
            }
            Err(e) if http::status_of(&e) == Some(429) => {
                bail!("Roblox is limiting server lookups right now. Wait a few seconds and try again.")
            }
            Err(e) => return Err(e),
        }
    };
    let list = arr(&res["data"])
        .iter()
        .map(|x| ServerEntry {
            id: s(&x["id"]),
            playing: u(&x["playing"]),
            max_players: u(&x["maxPlayers"]),
            ping: opt_u(&x["ping"]),
            fps: x["fps"].as_f64(),
        })
        .collect();
    Ok((list, opt_s(&res["nextPageCursor"])))
}

/// Pick a server for a group of `group_size` players.
/// best-fit: the fullest server that still has room for everyone.
pub async fn find_server(place_id: u64, group_size: u64, strategy: &str) -> Result<Option<ServerEntry>> {
    let mut all = vec![];
    let mut cursor: Option<String> = None;
    for _ in 0..3 {
        let (page, next) = servers(place_id, cursor.as_deref(), strategy == "emptiest", false).await?;
        all.extend(page);
        if next.is_none() {
            break;
        }
        cursor = next;
    }
    let fits: Vec<&ServerEntry> = all.iter().filter(|s| s.max_players.saturating_sub(s.playing) >= group_size.max(1)).collect();
    Ok(match strategy {
        "fullest" | "best-fit" => fits.into_iter().max_by_key(|s| s.playing).cloned(),
        "emptiest" => fits.into_iter().min_by_key(|s| s.playing).cloned(),
        "random" => {
            if fits.is_empty() {
                None
            } else {
                Some(fits[rand::random_range(0..fits.len())].clone())
            }
        }
        _ => fits.first().map(|s| (*s).clone()),
    })
}

/// Some other public server with room.
pub async fn other_server(place_id: u64, current: Option<&str>) -> Result<Option<String>> {
    let mut cursor: Option<String> = None;
    for _ in 0..3 {
        let (list, next) = servers(place_id, cursor.as_deref(), false, false).await?;
        let mut options: Vec<_> = list.into_iter().filter(|s| Some(&*s.id) != current && s.playing < s.max_players).collect();
        if !options.is_empty() {
            return Ok(Some(options.swap_remove(rand::random_range(0..options.len())).id));
        }
        cursor = next;
        if cursor.is_none() {
            break;
        }
    }
    Ok(None)
}

pub async fn resolve_share_link(code: &str) -> Result<(u64, String)> {
    let cookie = active_cookie();
    let v: Value = http::post(
        "https://apis.roblox.com/sharelinks/v1/resolve-link",
        cookie.as_deref(),
        json!({ "linkId": code, "linkType": "Server" }),
    )
    .await?;
    let d = &v["privateServerInviteData"];
    let (place, link) = (u(&d["placeId"]), s(&d["linkCode"]));
    if place == 0 || link.is_empty() {
        bail!("That share link has expired or isn't a server invite.");
    }
    Ok((place, link))
}

#[derive(Clone, Debug, Default)]
pub struct PrivateServer {
    pub id: u64,
    pub name: String,
    pub game_name: String,
    pub universe_id: u64,
    pub place_id: u64,
    pub owner_name: String,
    pub owned: bool,
    pub active: bool,
    pub expires: String,
    pub will_renew: bool,
    pub price: Option<i64>,
    pub icon: Option<String>,
}

/// Private servers you own or were given access to.
pub async fn private_servers() -> Result<Vec<PrivateServer>> {
    let (uid, cookie) = active()?;
    let mut out = vec![];
    for tab in ["MyPrivateServers", "OtherPrivateServers"] {
        let mut cursor = String::new();
        for _ in 0..5 {
            let url = format!(
                "https://games.roblox.com/v1/private-servers/my-private-servers?privateServersTab={tab}&itemsPerPage=100{}",
                if cursor.is_empty() { String::new() } else { format!("&cursor={}", enc(&cursor)) }
            );
            let v: Value = http::get(&url, Some(&cookie)).await?;
            for x in arr(&v["data"]) {
                out.push(PrivateServer {
                    id: u(&x["privateServerId"]),
                    name: opt_s(&x["name"]).unwrap_or_else(|| s(&x["universeName"])),
                    game_name: s(&x["universeName"]),
                    universe_id: u(&x["universeId"]),
                    place_id: u(&x["placeId"]),
                    owner_name: s(&x["ownerName"]),
                    owned: u(&x["ownerId"]) == uid,
                    active: x["active"].as_bool().unwrap_or(true),
                    expires: s(&x["expirationDate"]),
                    will_renew: x["willRenew"].as_bool().unwrap_or(false),
                    price: x["priceInRobux"].as_i64(),
                    icon: None,
                });
            }
            cursor = s(&v["nextPageCursor"]);
            if cursor.is_empty() {
                break;
            }
        }
    }
    let ids: Vec<u64> = out.iter().map(|p| p.universe_id).collect();
    let icons = thumbnails(Thumb::GameIcon, &ids, "150x150").await;
    for p in &mut out {
        p.icon = icons.get(&p.universe_id).cloned();
    }
    Ok(out)
}

/// The invite link of a private server you own, if it has one.
pub async fn private_server_link(server_id: u64) -> Result<Option<String>> {
    let (_, cookie) = active()?;
    let info: Value = http::get(format!("https://games.roblox.com/v1/vip-servers/{server_id}"), Some(&cookie)).await?;
    Ok(opt_s(&info["link"]).filter(|l| !l.is_empty()))
}

/// How to join a private server. Returns (root place id, link code, access code).
pub async fn private_server_join(server_id: u64, place_id: u64) -> Result<(u64, Option<String>, Option<String>)> {
    let (_, cookie) = active()?;
    let info: Value = http::get(format!("https://games.roblox.com/v1/vip-servers/{server_id}"), Some(&cookie)).await.unwrap_or_default();
    let root = opt_u(&info["game"]["rootPlace"]["id"]).unwrap_or(place_id);
    if let Some(link) = opt_s(&info["link"]) {
        if let Ok(url) = url::Url::parse(&link) {
            let q = |k: &str| url.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.to_string());
            if let Some(code) = q("privateServerLinkCode") {
                return Ok((root, Some(code), None));
            }
            if let (Some(share), true) = (q("code"), url.path().to_ascii_lowercase().contains("share")) {
                if let Ok((p, code)) = resolve_share_link(&share).await {
                    return Ok((if p > 0 { p } else { root }, Some(code), None));
                }
            }
        }
    }
    let mut cursor = String::new();
    for _ in 0..5 {
        let v: Value = http::get(
            &format!(
                "https://games.roblox.com/v1/games/{root}/private-servers?limit=100{}",
                if cursor.is_empty() { String::new() } else { format!("&cursor={}", enc(&cursor)) }
            ),
            Some(&cookie),
        )
        .await?;
        if let Some(hit) = arr(&v["data"]).iter().find(|x| u(&x["vipServerId"]) == server_id && x["accessCode"].is_string()) {
            return Ok((root, None, opt_s(&hit["accessCode"])));
        }
        cursor = s(&v["nextPageCursor"]);
        if cursor.is_empty() {
            break;
        }
    }
    bail!("Roblox didn't give Ruvai a way into this server. If you own it, generate an invite link for it on roblox.com once.")
}

#[derive(Clone, Debug, Default)]
pub struct Badge {
    pub id: u64,
    pub name: String,
    pub description: String,
    pub icon: Option<String>,
    pub win_rate: f64,
    pub awarded: u64,
    pub owned: bool,
}

pub async fn game_badges(universe_id: u64) -> Result<Vec<Badge>> {
    let v: Value =
        http::get(format!("https://badges.roblox.com/v1/universes/{universe_id}/badges?limit=100&sortOrder=Asc"), None).await?;
    let mut list: Vec<Badge> = arr(&v["data"])
        .iter()
        .map(|b| Badge {
            id: u(&b["id"]),
            name: s(&b["name"]),
            description: s(&b["description"]),
            icon: None,
            win_rate: b["statistics"]["winRatePercentage"].as_f64().unwrap_or(0.0),
            awarded: u(&b["statistics"]["awardedCount"]),
            owned: false,
        })
        .collect();
    let icon_ids: Vec<u64> = arr(&v["data"]).iter().map(|b| u(&b["iconImageId"])).collect();
    let icons = thumbnails(Thumb::Asset, &icon_ids, "150x150").await;
    for (b, id) in list.iter_mut().zip(icon_ids) {
        b.icon = icons.get(&id).cloned();
    }
    if let Ok((uid, cookie)) = active() {
        let ids: Vec<u64> = list.iter().map(|b| b.id).collect();
        for g in ids.chunks(100) {
            if let Ok(r) = http::get::<Value>(
                &format!("https://badges.roblox.com/v1/users/{uid}/badges/awarded-dates?badgeIds={}", ids_csv(g)),
                Some(&cookie),
            )
            .await
            {
                for x in arr(&r["data"]) {
                    let id = u(&x["badgeId"]);
                    if let Some(b) = list.iter_mut().find(|b| b.id == id) {
                        b.owned = true;
                    }
                }
            }
        }
    }
    Ok(list)
}

/// Badges the active account earned in a year (newest ~1000 checked).
pub async fn badges_earned_in_year(year: i32) -> Result<u64> {
    let (uid, cookie) = active()?;
    let mut count = 0;
    let mut cursor = String::new();
    for _ in 0..10 {
        let v: Value = http::get(
            &format!(
                "https://badges.roblox.com/v1/users/{uid}/badges?limit=100&sortOrder=Desc{}",
                if cursor.is_empty() { String::new() } else { format!("&cursor={}", enc(&cursor)) }
            ),
            Some(&cookie),
        )
        .await?;
        let ids: Vec<u64> = arr(&v["data"]).iter().map(|b| u(&b["id"])).collect();
        if ids.is_empty() {
            break;
        }
        let dates: Value = http::get(
            &format!("https://badges.roblox.com/v1/users/{uid}/badges/awarded-dates?badgeIds={}", ids_csv(&ids)),
            Some(&cookie),
        )
        .await
        .unwrap_or_default();
        let years: Vec<i32> = arr(&dates["data"])
            .iter()
            .filter_map(|d| d["awardedDate"].as_str()?.get(0..4)?.parse().ok())
            .collect();
        count += years.iter().filter(|y| **y == year).count() as u64;
        if !years.is_empty() && years.iter().all(|y| *y < year) {
            break;
        }
        cursor = s(&v["nextPageCursor"]);
        if cursor.is_empty() {
            break;
        }
    }
    Ok(count)
}

/// Games a user made (for profiles).
pub async fn user_games(user_id: u64) -> Vec<GameCard> {
    let Ok(v) = http::get::<Value>(format!("https://games.roblox.com/v2/users/{user_id}/games?accessFilter=2&limit=10&sortOrder=Desc"), None).await
    else {
        return vec![];
    };
    let cards = arr(&v["data"]).iter().map(|g| {
        let mut c = to_card(g, u(&g["id"]));
        c.place_id = u(&g["rootPlace"]["id"]);
        c.player_count = None;
        c.up_votes = None;
        let _ = i(&g["placeVisits"]);
        c
    });
    with_icons(cards.collect()).await
}

/// "Popular with your friends": games several friends played lately or are in now.
pub async fn friends_popular() -> Result<Vec<(GameCard, crate::insights::PopularRank)>> {
    let live = crate::api::social::friends().await.unwrap_or_default();
    let ranked = crate::insights::friends_popular(&live);
    let ids: Vec<u64> = ranked.iter().map(|r| r.universe_id).collect();
    let cards = game_cards(&ids).await?;
    Ok(ranked.into_iter().filter_map(|r| cards.iter().find(|c| c.universe_id == r.universe_id).cloned().map(|c| (c, r))).collect())
}

static BANNERS: LazyLock<Mutex<HashMap<u64, Option<String>>>> = LazyLock::new(Default::default);

/// Each game's first wide (16:9) thumbnail, 768×432. Cached; games without
/// one map to None so they aren't asked for again.
pub async fn banners(universe_ids: &[u64]) -> HashMap<u64, String> {
    let mut out = HashMap::new();
    let mut missing = vec![];
    {
        let cache = BANNERS.lock();
        for id in universe_ids {
            match cache.get(id) {
                Some(Some(u)) => {
                    out.insert(*id, u.clone());
                }
                Some(None) => {}
                None => missing.push(*id),
            }
        }
    }
    for chunk in missing.chunks(50) {
        let url = format!(
            "https://thumbnails.roblox.com/v1/games/multiget/thumbnails?universeIds={}&countPerUniverse=1&defaults=true&size=768x432&format=Webp&isCircular=false",
            ids_csv(chunk)
        );
        let Ok(v) = http::get::<Value>(url, None).await else { continue };
        let mut cache = BANNERS.lock();
        for id in chunk {
            cache.insert(*id, None);
        }
        for g in arr(&v["data"]) {
            let id = u(&g["universeId"]);
            let img = arr(&g["thumbnails"]).first().and_then(|t| t["imageUrl"].as_str()).filter(|s| !s.is_empty()).map(str::to_string);
            if let Some(img) = img {
                cache.insert(id, Some(img.clone()));
                out.insert(id, img);
            }
        }
    }
    out
}
