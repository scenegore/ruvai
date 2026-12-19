//! Friends, presence, players, profiles, chat, communities, inbox, party.

use super::games::GameCard;
use super::{Thumb, active, active_cookie, arr, opt_s, opt_u, s, thumb, thumbnails, u, user_names};
use crate::http::{self, enc};
use anyhow::{Result, anyhow, bail};
use reqwest::Method;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Presence {
    InGame,
    InStudio,
    Online,
    Invisible,
    #[default]
    Offline,
}

impl Presence {
    pub fn from_code(n: u64) -> Self {
        match n {
            1 => Self::Online,
            2 => Self::InGame,
            3 => Self::InStudio,
            4 => Self::Invisible,
            _ => Self::Offline,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::InGame => "In game",
            Self::InStudio => "In Studio",
            Self::Online => "Online",
            Self::Invisible => "Invisible",
            Self::Offline => "Offline",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct PresenceInfo {
    pub presence: Presence,
    pub last_location: String,
    pub place_id: Option<u64>,
    pub game_id: Option<String>,
    pub universe_id: Option<u64>,
}

pub async fn presence_for(ids: &[u64]) -> HashMap<u64, PresenceInfo> {
    let cookie = active_cookie();
    let mut map = HashMap::new();
    for g in ids.chunks(100) {
        if let Ok(v) = http::post::<Value>("https://presence.roblox.com/v1/presence/users", cookie.as_deref(), json!({ "userIds": g })).await {
            for p in arr(&v["userPresences"]) {
                map.insert(
                    u(&p["userId"]),
                    PresenceInfo {
                        presence: Presence::from_code(u(&p["userPresenceType"])),
                        last_location: s(&p["lastLocation"]),
                        place_id: opt_u(&p["placeId"]),
                        game_id: opt_s(&p["gameId"]),
                        universe_id: opt_u(&p["universeId"]),
                    },
                );
            }
        }
    }
    map
}

#[derive(Clone, Debug, Default)]
pub struct Friend {
    pub user_id: u64,
    pub username: String,
    pub display_name: String,
    pub headshot: Option<String>,
    pub info: PresenceInfo,
    pub mutual: bool,
}

async fn people(ids: Vec<u64>, with_presence: bool) -> Vec<Friend> {
    let (names, heads) = tokio::join!(user_names(&ids), thumbnails(Thumb::Headshot, &ids, "150x150"));
    let pres = if with_presence { presence_for(&ids).await } else { HashMap::new() };
    let mut list: Vec<Friend> = ids
        .iter()
        .map(|id| {
            let n = names.get(id);
            Friend {
                user_id: *id,
                username: n.map(|n| n.name.clone()).unwrap_or_else(|| id.to_string()),
                display_name: n.map(|n| if n.display_name.is_empty() { n.name.clone() } else { n.display_name.clone() }).unwrap_or_else(|| id.to_string()),
                headshot: heads.get(id).cloned(),
                info: pres.get(id).cloned().unwrap_or_default(),
                mutual: false,
            }
        })
        .collect();
    list.sort_by(|a, b| a.info.presence.cmp(&b.info.presence).then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase())));
    list
}

pub async fn friends() -> Result<Vec<Friend>> {
    let (uid, cookie) = active()?;
    let v: Value = http::get(format!("https://friends.roblox.com/v1/users/{uid}/friends"), Some(&cookie)).await?;
    let ids: Vec<u64> = arr(&v["data"]).iter().map(|f| u(&f["id"])).filter(|id| *id > 0).collect();
    let list = people(ids, true).await;
    crate::insights::record_friends(&list);
    Ok(list)
}

async fn friend_ids(user_id: u64, cookie: Option<&str>) -> Result<Vec<u64>> {
    let mut ids = vec![];
    let mut cursor = String::new();
    for _ in 0..20 {
        let url = format!(
            "https://friends.roblox.com/v1/users/{user_id}/friends/find?limit=50{}",
            if cursor.is_empty() { String::new() } else { format!("&cursor={}", enc(&cursor)) }
        );
        match http::get::<Value>(&url, cookie).await {
            Ok(v) => {
                ids.extend(arr(&v["PageItems"]).iter().map(|f| u(&f["id"])).filter(|id| *id > 0));
                cursor = s(&v["NextCursor"]);
                if cursor.is_empty() {
                    return Ok(ids);
                }
            }
            Err(e) if ids.is_empty() => {
                let v: Value = http::get(format!("https://friends.roblox.com/v1/users/{user_id}/friends"), cookie)
                    .await
                    .map_err(|_| e)?;
                return Ok(arr(&v["data"]).iter().map(|f| u(&f["id"])).collect());
            }
            Err(_) => break,
        }
    }
    Ok(ids)
}

/// Someone else's friends (mutual friends first).
pub async fn friends_of(user_id: u64) -> Result<Vec<Friend>> {
    let (me, cookie) = active()?;
    let ids = friend_ids(user_id, Some(&cookie)).await.map_err(|e| {
        if e.to_string().to_lowercase().contains("invalid or does not exist") {
            anyhow!("Their friends list is private, so Roblox won't show it.")
        } else {
            e
        }
    })?;
    let mine: HashSet<u64> = if me == user_id { HashSet::new() } else { friend_ids(me, Some(&cookie)).await.unwrap_or_default().into_iter().collect() };
    let mut list = people(ids, true).await;
    for f in &mut list {
        f.mutual = mine.contains(&f.user_id);
    }
    list.sort_by_key(|f| (!f.mutual, f.info.presence));
    Ok(list)
}

#[derive(Clone, Debug, Default)]
pub struct FriendRequest {
    pub user_id: u64,
    pub username: String,
    pub display_name: String,
    pub headshot: Option<String>,
    pub sent_at: String,
}

pub async fn friend_requests() -> Result<Vec<FriendRequest>> {
    let (_, cookie) = active()?;
    let v: Value = http::get("https://friends.roblox.com/v1/my/friends/requests?limit=50&sortOrder=Desc", Some(&cookie)).await?;
    let ids: Vec<u64> = arr(&v["data"]).iter().map(|r| u(&r["id"])).collect();
    let (names, heads) = tokio::join!(user_names(&ids), thumbnails(Thumb::Headshot, &ids, "150x150"));
    Ok(arr(&v["data"])
        .iter()
        .map(|r| {
            let id = u(&r["id"]);
            FriendRequest {
                user_id: id,
                username: names.get(&id).map(|n| n.name.clone()).unwrap_or_else(|| s(&r["name"])),
                display_name: names.get(&id).map(|n| n.display_name.clone()).unwrap_or_else(|| s(&r["displayName"])),
                headshot: heads.get(&id).cloned(),
                sent_at: s(&r["friendRequest"]["sentAt"]),
            }
        })
        .collect())
}

#[derive(Clone, Copy, Debug)]
pub enum FriendAction {
    Accept,
    Decline,
    Unfriend,
    Request,
}

pub async fn friend_action(action: FriendAction, target: u64) -> Result<()> {
    let (_, cookie) = active()?;
    let (path, body) = match action {
        FriendAction::Accept => ("accept-friend-request", json!({})),
        FriendAction::Decline => ("decline-friend-request", json!({})),
        FriendAction::Unfriend => ("unfriend", json!({})),
        FriendAction::Request => ("request-friendship", json!({ "friendshipOriginSourceType": "UserProfile" })),
    };
    http::post_ok(&format!("https://friends.roblox.com/v1/users/{target}/{path}"), Some(&cookie), Some(body)).await
}

/// Send friend requests between your saved accounts (alts befriend each other).
pub async fn befriend_accounts(user_ids: &[u64]) -> Result<usize> {
    let mut sent = 0;
    for (i, a) in user_ids.iter().enumerate() {
        for b in &user_ids[i + 1..] {
            let (Some(ca), Some(cb)) = (crate::accounts::ACCOUNTS.cookie_for(*a), crate::accounts::ACCOUNTS.cookie_for(*b)) else { continue };
            let req = http::post_ok(
                &format!("https://friends.roblox.com/v1/users/{b}/request-friendship"),
                Some(&ca),
                Some(json!({ "friendshipOriginSourceType": "UserProfile" })),
            )
            .await;
            if req.is_ok() {
                let _ = http::post_ok(&format!("https://friends.roblox.com/v1/users/{a}/accept-friend-request"), Some(&cb), Some(json!({}))).await;
                sent += 1;
            }
            tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        }
    }
    Ok(sent)
}

#[derive(Clone, Debug, Default)]
pub struct PlayerResult {
    pub user_id: u64,
    pub username: String,
    pub display_name: String,
    pub verified: bool,
    pub headshot: Option<String>,
}

pub async fn search_players(keyword: &str) -> Result<Vec<PlayerResult>> {
    let q = keyword.trim();
    if q.len() < 3 {
        bail!("Type at least 3 characters.");
    }
    let raw: Vec<(u64, String, String, bool)> =
        match http::get::<Value>(format!("https://users.roblox.com/v1/users/search?keyword={}&limit=25", enc(q)), None).await {
            Ok(v) => arr(&v["data"])
                .iter()
                .map(|x| (u(&x["id"]), s(&x["name"]), s(&x["displayName"]), x["hasVerifiedBadge"].as_bool().unwrap_or(false)))
                .collect(),
            Err(e) if matches!(http::status_of(&e), Some(429 | 400)) => match super::lookup_user(q).await {
                Ok(x) => vec![(x.user_id, x.username, x.display_name, false)],
                Err(_) => vec![],
            },
            Err(e) => return Err(e),
        };
    let ids: Vec<u64> = raw.iter().map(|r| r.0).collect();
    let heads = thumbnails(Thumb::Headshot, &ids, "150x150").await;
    Ok(raw
        .into_iter()
        .map(|(id, n, d, v)| PlayerResult { user_id: id, username: n, display_name: d, verified: v, headshot: heads.get(&id).cloned() })
        .collect())
}

#[derive(Clone, Debug, Default)]
pub struct GroupRef {
    pub id: u64,
    pub name: String,
    pub role: String,
    pub icon: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Profile {
    pub user_id: u64,
    pub username: String,
    pub display_name: String,
    pub description: String,
    pub created: String,
    pub banned: bool,
    pub verified: bool,
    pub headshot: Option<String>,
    pub avatar: Option<String>,
    pub friends: u64,
    pub followers: u64,
    pub following: u64,
    pub info: PresenceInfo,
    pub previous_names: Vec<String>,
    pub groups: Vec<GroupRef>,
    pub games: Vec<GameCard>,
    pub is_friend: bool,
}

pub async fn profile(user_id: u64) -> Result<Profile> {
    let me = crate::settings::state().active_user_id;
    let cookie = active_cookie();
    let c = cookie.as_deref();
    let count = |url: String| async move { http::get::<Value>(&url, c).await.map(|v| u(&v["count"])).unwrap_or(0) };
    let (user, friends_n, followers_n, following_n, head, avatar, history, groups, games) = tokio::join!(
        http::get::<Value>(format!("https://users.roblox.com/v1/users/{user_id}"), None),
        count(format!("https://friends.roblox.com/v1/users/{user_id}/friends/count")),
        count(format!("https://friends.roblox.com/v1/users/{user_id}/followers/count")),
        count(format!("https://friends.roblox.com/v1/users/{user_id}/followings/count")),
        thumb(Thumb::Headshot, user_id, "150x150"),
        thumb(Thumb::Avatar, user_id, "420x420"),
        http::get::<Value>(format!("https://users.roblox.com/v1/users/{user_id}/username-history?limit=10&sortOrder=Desc"), None),
        http::get::<Value>(format!("https://groups.roblox.com/v2/users/{user_id}/groups/roles"), None),
        super::games::user_games(user_id),
    );
    let user = user?;
    let pres = presence_for(&[user_id]).await.remove(&user_id).unwrap_or_default();
    let groups = groups.unwrap_or_default();
    let gids: Vec<u64> = arr(&groups["data"]).iter().take(12).map(|g| u(&g["group"]["id"])).collect();
    let gicons = thumbnails(Thumb::GroupIcon, &gids, "150x150").await;
    let is_friend = match (me, c) {
        (Some(me), Some(c)) if me != user_id => http::get::<Value>(format!("https://friends.roblox.com/v1/users/{me}/friends/statuses?userIds={user_id}"), Some(c))
            .await
            .map(|v| arr(&v["data"]).iter().any(|f| u(&f["id"]) == user_id && f["status"] == "Friends"))
            .unwrap_or(false),
        _ => false,
    };
    let name = s(&user["name"]);
    Ok(Profile {
        user_id,
        username: name.clone(),
        display_name: s(&user["displayName"]),
        description: s(&user["description"]),
        created: s(&user["created"]),
        banned: user["isBanned"].as_bool().unwrap_or(false),
        verified: user["hasVerifiedBadge"].as_bool().unwrap_or(false),
        headshot: head,
        avatar,
        friends: friends_n,
        followers: followers_n,
        following: following_n,
        info: pres,
        previous_names: history.map(|h| arr(&h["data"]).iter().map(|x| s(&x["name"])).filter(|n| *n != name).collect()).unwrap_or_default(),
        groups: arr(&groups["data"])
            .iter()
            .take(12)
            .map(|g| {
                let id = u(&g["group"]["id"]);
                GroupRef { id, name: s(&g["group"]["name"]), role: s(&g["role"]["name"]), icon: gicons.get(&id).cloned() }
            })
            .collect(),
        games,
        is_friend,
    })
}

#[derive(Clone, Debug, Default)]
pub struct WornItem {
    pub asset_id: u64,
    pub name: String,
    pub thumbnail: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ProfileExtras {
    pub favorites: Vec<GameCard>,
    pub wearing: Vec<WornItem>,
    /// (count, rap, value)
    pub limiteds: Option<(usize, i64, i64)>,
    pub mutual_friends: Option<usize>,
}

pub async fn profile_extras(user_id: u64) -> Result<ProfileExtras> {
    let me = crate::settings::state().active_user_id;
    let cookie = active_cookie();
    let c = cookie.as_deref();
    let (favs, wearing, can_view) = tokio::join!(
        http::get::<Value>(format!("https://games.roblox.com/v2/users/{user_id}/favorite/games?limit=10&sortOrder=Desc"), None),
        http::get::<Value>(format!("https://avatar.roblox.com/v1/users/{user_id}/currently-wearing"), None),
        http::get::<Value>(format!("https://inventory.roblox.com/v1/users/{user_id}/can-view-inventory"), c),
    );
    let fav_ids: Vec<u64> = favs.map(|v| arr(&v["data"]).iter().map(|g| u(&g["id"])).collect()).unwrap_or_default();
    let favorites = super::games::game_cards(&fav_ids).await.unwrap_or_default();
    let ids: Vec<u64> = wearing.map(|v| arr(&v["assetIds"]).iter().map(u).take(30).collect()).unwrap_or_default();
    let thumbs = thumbnails(Thumb::Asset, &ids, "150x150").await;
    let names = super::economy::item_names(&ids).await;
    let mut out = ProfileExtras {
        favorites,
        wearing: ids
            .iter()
            .map(|id| WornItem { asset_id: *id, name: names.get(id).cloned().unwrap_or_else(|| "Item".into()), thumbnail: thumbs.get(id).cloned() })
            .collect(),
        ..Default::default()
    };
    if can_view.map(|v| v["canView"].as_bool().unwrap_or(false)).unwrap_or(false) {
        if let Ok(items) = super::economy::collectibles(Some(user_id)).await {
            let vals = super::economy::item_values().await.unwrap_or_default();
            let rap: i64 = items.iter().map(|i| i.rap).sum();
            let value: i64 = items.iter().map(|i| vals.get(&i.asset_id).map(|v| v.value).filter(|v| *v > 0).unwrap_or(i.rap)).sum();
            out.limiteds = Some((items.len(), rap, value));
        }
    }
    if let Some(me) = me.filter(|m| *m != user_id) {
        let (mine, theirs) = tokio::join!(friend_ids(me, c), friend_ids(user_id, c));
        if let (Ok(mine), Ok(theirs)) = (mine, theirs) {
            let set: HashSet<u64> = mine.into_iter().collect();
            out.mutual_friends = Some(theirs.iter().filter(|id| set.contains(id)).count());
        }
    }
    Ok(out)
}

// ── Chat ────────────────────────────────────────────────────────────────────

const CHAT: &str = "https://apis.roblox.com/platform-chat-api/v1";

#[derive(Clone, Debug, Default)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub is_group: bool,
    pub other_user_id: Option<u64>,
    pub avatar: Option<String>,
    pub unread: u64,
    pub updated_at: String,
    pub preview: String,
}

pub async fn conversations() -> Result<Vec<Conversation>> {
    let (uid, cookie) = active()?;
    let v: Value = http::get(format!("{CHAT}/get-user-conversations?include_user_data=true&pageSize=50"), Some(&cookie)).await?;
    let mut others: Vec<u64> = arr(&v["conversations"])
        .iter()
        .flat_map(|c| arr(&c["participant_user_ids"]).iter().map(u))
        .filter(|id| *id != uid)
        .collect();
    others.sort_unstable();
    others.dedup();
    let (names, heads) = tokio::join!(user_names(&others), thumbnails(Thumb::Headshot, &others, "150x150"));
    Ok(arr(&v["conversations"])
        .iter()
        .map(|c| {
            let parts: Vec<u64> = arr(&c["participant_user_ids"]).iter().map(u).collect();
            let other = parts.iter().copied().find(|id| *id != uid);
            let is_group = c["type"] != "one_to_one" && parts.len() > 2;
            let display = |id: u64| names.get(&id).map(|n| n.display_name.clone()).unwrap_or_else(|| id.to_string());
            let title = if c["is_default_name"] == false && !s(&c["name"]).is_empty() {
                s(&c["name"])
            } else if is_group {
                parts.iter().filter(|id| **id != uid).map(|id| display(*id)).collect::<Vec<_>>().join(", ")
            } else {
                other.map(display).filter(|t| !t.is_empty()).unwrap_or_else(|| opt_s(&c["name"]).unwrap_or_else(|| "Chat".into()))
            };
            Conversation {
                id: s(&c["id"]),
                title,
                is_group,
                other_user_id: if is_group { None } else { other },
                avatar: other.and_then(|o| heads.get(&o).cloned()),
                unread: u(&c["unread_message_count"]),
                updated_at: s(&c["updated_at"]),
                preview: s(&c["preview_message"]["content"]),
            }
        })
        .collect())
}

#[derive(Clone, Debug, Default)]
pub struct ChatMessage {
    pub id: String,
    pub content: String,
    pub sender_id: u64,
    pub sender_name: String,
    pub mine: bool,
    pub created_at: String,
}

pub async fn chat_messages(conversation_id: &str) -> Result<Vec<ChatMessage>> {
    let (uid, cookie) = active()?;
    let v: Value =
        http::get(format!("{CHAT}/get-conversation-messages?conversation_id={}&pageSize=50", enc(conversation_id)), Some(&cookie)).await?;
    let mut ids: Vec<u64> = arr(&v["messages"]).iter().map(|m| u(&m["sender_user_id"])).collect();
    ids.sort_unstable();
    ids.dedup();
    let names = user_names(&ids).await;
    let mut out: Vec<ChatMessage> = arr(&v["messages"])
        .iter()
        .filter(|m| m["is_deleted"] != true)
        .map(|m| {
            let sid = u(&m["sender_user_id"]);
            ChatMessage {
                id: s(&m["id"]),
                content: s(&m["content"]),
                sender_id: sid,
                sender_name: names.get(&sid).map(|n| n.display_name.clone()).unwrap_or_else(|| sid.to_string()),
                mine: sid == uid,
                created_at: s(&m["created_at"]),
            }
        })
        .collect();
    out.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    Ok(out)
}

pub async fn send_chat(conversation_id: &str, content: &str) -> Result<()> {
    let (_, cookie) = active()?;
    let text = content.trim();
    if text.is_empty() {
        return Ok(());
    }
    http::post_ok(
        &format!("{CHAT}/send-messages"),
        Some(&cookie),
        Some(json!({ "conversation_id": conversation_id, "messages": [{ "content": text }] })),
    )
    .await
}

pub async fn mark_chat_read(conversation_id: &str) {
    if let Ok((_, cookie)) = active() {
        let _ = http::post_ok(&format!("{CHAT}/mark-conversations"), Some(&cookie), Some(json!({ "conversation_ids": [conversation_id] }))).await;
    }
}

// ── Communities ─────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
pub struct Community {
    pub id: u64,
    pub name: String,
    pub member_count: u64,
    pub role: String,
    pub rank: u64,
    pub icon: Option<String>,
    pub owner_id: Option<u64>,
}

pub async fn communities() -> Result<Vec<Community>> {
    let (uid, cookie) = active()?;
    let v: Value = http::get(format!("https://groups.roblox.com/v2/users/{uid}/groups/roles"), Some(&cookie)).await?;
    let ids: Vec<u64> = arr(&v["data"]).iter().map(|g| u(&g["group"]["id"])).collect();
    let icons = thumbnails(Thumb::GroupIcon, &ids, "150x150").await;
    Ok(arr(&v["data"])
        .iter()
        .map(|g| {
            let id = u(&g["group"]["id"]);
            Community {
                id,
                name: s(&g["group"]["name"]),
                member_count: u(&g["group"]["memberCount"]),
                role: s(&g["role"]["name"]),
                rank: u(&g["role"]["rank"]),
                icon: icons.get(&id).cloned(),
                owner_id: opt_u(&g["group"]["owner"]["userId"]),
            }
        })
        .collect())
}

#[derive(Clone, Debug, Default)]
pub struct CommunityMember {
    pub user_id: u64,
    pub username: String,
    pub display_name: String,
    pub role: String,
    pub headshot: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct CommunityDetails {
    pub id: u64,
    pub name: String,
    pub description: String,
    pub member_count: u64,
    pub owner: Option<String>,
    pub icon: Option<String>,
    /// (body, poster, updated)
    pub shout: Option<(String, String, String)>,
    pub members: Vec<CommunityMember>,
    pub games: Vec<GameCard>,
}

pub async fn community_details(group_id: u64) -> Result<CommunityDetails> {
    let (_, cookie) = active()?;
    let (info, members, games, icon) = tokio::join!(
        http::get::<Value>(format!("https://groups.roblox.com/v1/groups/{group_id}"), Some(&cookie)),
        http::get::<Value>(format!("https://groups.roblox.com/v1/groups/{group_id}/users?limit=25&sortOrder=Desc"), Some(&cookie)),
        http::get::<Value>(format!("https://games.roblox.com/v2/groups/{group_id}/gamesV2?accessFilter=2&limit=10&sortOrder=Desc"), None),
        thumb(Thumb::GroupIcon, group_id, "420x420"),
    );
    let info = info?;
    let members = members.unwrap_or_default();
    let mids: Vec<u64> = arr(&members["data"]).iter().map(|m| u(&m["user"]["userId"])).collect();
    let heads = thumbnails(Thumb::Headshot, &mids, "150x150").await;
    let gids: Vec<u64> = games.map(|g| arr(&g["data"]).iter().map(|x| u(&x["id"])).collect()).unwrap_or_default();
    let shout = &info["shout"];
    Ok(CommunityDetails {
        id: group_id,
        name: s(&info["name"]),
        description: s(&info["description"]),
        member_count: u(&info["memberCount"]),
        owner: opt_s(&info["owner"]["username"]),
        icon,
        shout: opt_s(&shout["body"]).map(|b| (b, s(&shout["poster"]["username"]), s(&shout["updated"]))),
        members: arr(&members["data"])
            .iter()
            .map(|m| {
                let id = u(&m["user"]["userId"]);
                CommunityMember {
                    user_id: id,
                    username: s(&m["user"]["username"]),
                    display_name: s(&m["user"]["displayName"]),
                    role: s(&m["role"]["name"]),
                    headshot: heads.get(&id).cloned(),
                }
            })
            .collect(),
        games: super::games::game_cards(&gids).await.unwrap_or_default(),
    })
}

pub async fn leave_community(group_id: u64) -> Result<()> {
    let (uid, cookie) = active()?;
    let r = http::request(Method::DELETE, &format!("https://groups.roblox.com/v1/groups/{group_id}/users/{uid}"), http::Req::cookie(&cookie)).await?;
    if !r.ok() {
        bail!("Couldn't leave (status {}).", r.status.as_u16());
    }
    Ok(())
}

// ── Inbox ───────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
pub struct InboxMessage {
    pub id: u64,
    pub from: String,
    pub subject: String,
    pub body: String,
    pub created: String,
    pub is_read: bool,
    pub is_system: bool,
}

/// tab: Inbox | Sent | Archive
pub async fn inbox(tab: &str, page: u32) -> Result<(Vec<InboxMessage>, u32)> {
    let (_, cookie) = active()?;
    let v: Value = http::get(
        &format!("https://privatemessages.roblox.com/v1/messages?messageTab={tab}&pageNumber={page}&pageSize=20"),
        Some(&cookie),
    )
    .await?;
    let msgs = arr(&v["collection"])
        .iter()
        .map(|m| InboxMessage {
            id: u(&m["id"]),
            from: opt_s(&m["sender"]["displayName"]).or_else(|| opt_s(&m["sender"]["name"])).unwrap_or_else(|| "Roblox".into()),
            subject: s(&m["subject"]),
            body: s(&m["body"]),
            created: s(&m["created"]),
            is_read: m["isRead"].as_bool().unwrap_or(true),
            is_system: m["isSystemMessage"].as_bool().unwrap_or(false),
        })
        .collect();
    Ok((msgs, u(&v["totalPages"]) as u32))
}

pub async fn mark_inbox_read(ids: &[u64]) -> Result<()> {
    let (_, cookie) = active()?;
    http::post_ok("https://privatemessages.roblox.com/v1/messages/mark-read", Some(&cookie), Some(json!({ "messageIds": ids }))).await
}

// ── Online status privacy ───────────────────────────────────────────────────

const SETTINGS_API: &str = "https://apis.roblox.com/user-settings-api/v1/user-settings";

pub async fn online_status_setting() -> Result<(String, Vec<String>)> {
    let (_, cookie) = active()?;
    let v: Value = http::get(format!("{SETTINGS_API}/settings-and-options"), Some(&cookie)).await?;
    let x = &v["whoCanSeeMyOnlineStatus"];
    if x.is_null() {
        bail!("Roblox doesn't offer this setting for your account.");
    }
    Ok((s(&x["currentValue"]), arr(&x["options"]).iter().map(|o| s(&o["option"]["optionValue"])).collect()))
}

pub async fn set_online_status_setting(value: &str) -> Result<()> {
    let (_, cookie) = active()?;
    http::post_ok(SETTINGS_API, Some(&cookie), Some(json!({ "whoCanSeeMyOnlineStatus": value }))).await
}

// ── Party (Roblox "group up") ───────────────────────────────────────────────

const GROUP_UP: &str = "https://apis.roblox.com/group-up/v1";

#[derive(Clone, Debug, Default)]
pub struct PartyMember {
    pub user_id: u64,
    pub username: String,
    pub display_name: String,
    pub headshot: Option<String>,
    pub info: PresenceInfo,
    pub invited: bool,
    pub you: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Party {
    pub id: String,
    pub leader_id: Option<u64>,
    pub channel_id: String,
    pub invited_you: bool,
    pub members: Vec<PartyMember>,
}

fn id_of(m: &Value) -> u64 {
    match m {
        Value::Number(_) | Value::String(_) => u(m),
        _ => [&m["userId"], &m["user_id"], &m["id"], &m["memberId"]].into_iter().map(u).find(|n| *n > 0).unwrap_or(0),
    }
}

pub async fn party() -> Result<Option<Party>> {
    let (uid, cookie) = active()?;
    let v: Value = http::get(format!("{GROUP_UP}/active-status"), Some(&cookie)).await?;
    let g = &v["groupUp"];
    if g.is_null() {
        return Ok(None);
    }
    let members: Vec<u64> = arr(&g["members"]).iter().map(id_of).filter(|i| *i > 0).collect();
    let invitees: Vec<u64> = arr(&g["invitees"]).iter().map(id_of).filter(|i| *i > 0 && !members.contains(i)).collect();
    let ids: Vec<u64> = members.iter().chain(&invitees).copied().collect();
    let (names, heads, pres) = tokio::join!(user_names(&ids), thumbnails(Thumb::Headshot, &ids, "150x150"), presence_for(&ids));
    Ok(Some(Party {
        id: [&g["groupUpId"], &g["squadId"], &g["id"]].into_iter().find_map(|x| opt_s(x).or_else(|| x.as_u64().map(|n| n.to_string()))).unwrap_or_default(),
        leader_id: Some(id_of(&g["initiatorId"])).filter(|n| *n > 0),
        channel_id: s(&g["parentChannelId"]),
        invited_you: invitees.contains(&uid) && !members.contains(&uid),
        members: ids
            .iter()
            .map(|id| PartyMember {
                user_id: *id,
                username: names.get(id).map(|n| n.name.clone()).unwrap_or_else(|| id.to_string()),
                display_name: names.get(id).map(|n| n.display_name.clone()).unwrap_or_else(|| id.to_string()),
                headshot: heads.get(id).cloned(),
                info: pres.get(id).cloned().unwrap_or_default(),
                invited: !members.contains(id),
                you: *id == uid,
            })
            .collect(),
    }))
}

pub async fn party_start(friend_user_id: u64) -> Result<Option<Party>> {
    let (_, cookie) = active()?;
    let v: Value = http::post(
        &format!("{CHAT}/create-conversations"),
        Some(&cookie),
        json!({ "conversations": [{ "type": "one_to_one", "participant_user_ids": [friend_user_id] }] }),
    )
    .await?;
    let channel = opt_s(&v["conversations"][0]["id"]).ok_or_else(|| anyhow!("Couldn't open a chat with them. You can only party with friends."))?;
    party_join(&channel).await
}

pub async fn party_join(channel_id: &str) -> Result<Option<Party>> {
    let (_, cookie) = active()?;
    http::post_ok(
        &format!("{GROUP_UP}/join-or-create-for-channel"),
        Some(&cookie),
        Some(json!({ "parentChannelId": channel_id, "leaveExisting": true })),
    )
    .await?;
    party().await
}

pub async fn party_leave(group_up_id: &str) -> Result<()> {
    let (_, cookie) = active()?;
    http::post_ok(&format!("{GROUP_UP}/leave"), Some(&cookie), Some(json!({ "groupUpId": group_up_id }))).await
}

#[derive(Clone, Debug, Default)]
pub struct PartyInvite {
    pub channel_id: String,
    pub from_user_id: u64,
    pub from_name: String,
    pub at: String,
    pub headshot: Option<String>,
}

/// Recent "started a party" system messages from friends.
pub async fn party_invites() -> Result<Vec<PartyInvite>> {
    let (uid, cookie) = active()?;
    let v: Value = http::get(format!("{CHAT}/get-user-conversations?cursor=&pageSize=20"), Some(&cookie)).await?;
    let now = chrono::Utc::now();
    let recent = |t: &str| chrono::DateTime::parse_from_rfc3339(t).map(|d| (now - d.with_timezone(&chrono::Utc)).num_hours() < 2).unwrap_or(false);
    let start_re = regex::Regex::new(r"(?i)^(.+?) started a party").unwrap();
    let end_re = regex::Regex::new(r"(?i)party (has )?ended|left the party|party is over").unwrap();
    let mut found = vec![];
    for c in arr(&v["conversations"]).iter().filter(|c| c["id"].is_string() && recent(&s(&c["updated_at"]))).take(6) {
        let id = s(&c["id"]);
        let msgs: Value =
            http::get(format!("{CHAT}/get-conversation-messages?conversation_id={id}&cursor=&pageSize=5"), Some(&cookie)).await.unwrap_or_default();
        for m in arr(&msgs["messages"]) {
            if m["type"] != "system" {
                continue;
            }
            let content = s(&m["content"]);
            if end_re.is_match(&content) {
                break;
            }
            if let Some(cap) = start_re.captures(&content) {
                let sender = u(&m["sender_user_id"]);
                if sender > 0 && sender != uid && recent(&s(&m["created_at"])) {
                    found.push(PartyInvite { channel_id: id.clone(), from_user_id: sender, from_name: cap[1].to_string(), at: s(&m["created_at"]), headshot: None });
                }
                break;
            }
        }
    }
    let ids: Vec<u64> = found.iter().map(|f| f.from_user_id).collect();
    let heads = thumbnails(Thumb::Headshot, &ids, "150x150").await;
    for f in &mut found {
        f.headshot = heads.get(&f.from_user_id).cloned();
    }
    Ok(found)
}
