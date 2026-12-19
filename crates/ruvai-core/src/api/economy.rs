//! Robux, catalog and purchases, trades, collectibles and values, portfolio,
//! tracked prices, community funds, account health.

use super::{Thumb, active, active_cookie, arr, opt_s, opt_u, s, thumbnails, u, i};
use crate::accounts::{ACCOUNTS, now_ms};
use crate::http::{self, enc};
use anyhow::{Result, anyhow, bail};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

pub async fn robux() -> Result<i64> {
    let (uid, cookie) = active()?;
    let v: Value = http::get(format!("https://economy.roblox.com/v1/users/{uid}/currency"), Some(&cookie)).await?;
    Ok(i(&v["robux"]))
}

// ── Catalog ─────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CatalogItem {
    pub id: u64,
    /// "Asset" | "Bundle"
    pub item_type: String,
    pub name: String,
    pub creator_name: String,
    pub price: Option<i64>,
    pub off_sale: bool,
    pub limited: bool,
    pub thumbnail: Option<String>,
}

pub const CATALOG_CATEGORIES: &[(&str, &str)] = &[
    ("Featured", "Category=1"),
    ("Accessories", "Category=11"),
    ("Clothing", "Category=3"),
    ("Bodies", "Category=4"),
    ("Heads", "Category=4&Subcategory=66"),
    ("Animations", "Category=12"),
    ("Emotes", "Category=12&Subcategory=39"),
    ("Collectibles", "Category=1&SalesTypeFilter=2"),
];

pub const CATALOG_SORTS: &[(&str, &str)] = &[
    ("Relevance", "SortType=0"),
    ("Best selling", "SortType=2&SortAggregation=5"),
    ("Recently updated", "SortType=3"),
    ("Price: low to high", "SortType=5"),
    ("Price: high to low", "SortType=4"),
];

fn to_item(x: &Value, thumb: Option<String>) -> CatalogItem {
    let price = x["lowestPrice"].as_i64().or_else(|| x["price"].as_i64());
    let status = s(&x["priceStatus"]);
    CatalogItem {
        id: u(&x["id"]),
        item_type: s(&x["itemType"]),
        name: s(&x["name"]),
        creator_name: s(&x["creatorName"]),
        price,
        off_sale: status == "Off Sale" || (price.is_none() && status != "Free"),
        limited: arr(&x["itemRestrictions"]).iter().any(|r| {
            let r = s(r);
            r.contains("Limited") || r.contains("Collectible")
        }),
        thumbnail: thumb,
    }
}

pub async fn catalog_search(query: &str, category: usize, sort: usize, cursor: Option<&str>) -> Result<(Vec<CatalogItem>, Option<String>)> {
    let mut params = vec![
        CATALOG_CATEGORIES.get(category).map(|c| c.1).unwrap_or("Category=1").to_string(),
        CATALOG_SORTS.get(sort).map(|c| c.1).unwrap_or("SortType=0").to_string(),
        "Limit=30".into(),
    ];
    if !query.trim().is_empty() {
        params.push(format!("keyword={}", enc(query.trim())));
    }
    if let Some(c) = cursor {
        params.push(format!("cursor={}", enc(c)));
    }
    let v: Value = http::get(format!("https://catalog.roblox.com/v2/search/items/details?{}", params.join("&")), None).await?;
    let data = arr(&v["data"]);
    let assets: Vec<u64> = data.iter().filter(|x| x["itemType"] == "Asset").map(|x| u(&x["id"])).collect();
    let bundles: Vec<u64> = data.iter().filter(|x| x["itemType"] == "Bundle").map(|x| u(&x["id"])).collect();
    let (a, b) = tokio::join!(thumbnails(Thumb::Asset, &assets, "150x150"), thumbnails(Thumb::Bundle, &bundles, "150x150"));
    let items = data
        .iter()
        .map(|x| {
            let id = u(&x["id"]);
            to_item(x, if x["itemType"] == "Asset" { a.get(&id) } else { b.get(&id) }.cloned())
        })
        .collect();
    Ok((items, opt_s(&v["nextPageCursor"])))
}

async fn raw_items(items: &[(String, u64)]) -> Result<Vec<Value>> {
    let cookie = active_cookie();
    let mut out = vec![];
    for g in items.chunks(100) {
        let body = json!({ "items": g.iter().map(|(t, id)| json!({ "itemType": t, "id": id })).collect::<Vec<_>>() });
        let v: Value = http::post("https://catalog.roblox.com/v1/catalog/items/details", cookie.as_deref(), body).await?;
        out.extend(arr(&v["data"]).iter().cloned());
    }
    Ok(out)
}

pub async fn item_names(asset_ids: &[u64]) -> HashMap<u64, String> {
    let list: Vec<(String, u64)> = asset_ids.iter().map(|id| ("Asset".to_string(), *id)).collect();
    raw_items(&list).await.unwrap_or_default().iter().map(|x| (u(&x["id"]), s(&x["name"]))).collect()
}

/// Buy an item with Robux. `expected_price` is what the user confirmed; if
/// Roblox now asks for anything else, nothing is bought.
pub async fn purchase(item_type: &str, id: u64, expected_price: i64) -> Result<String> {
    let (uid, cookie) = active()?;
    let item = raw_items(&[(item_type.to_string(), id)]).await?.into_iter().next().ok_or_else(|| anyhow!("Item not found."))?;
    let name = s(&item["name"]);
    if let Some(cid) = opt_s(&item["collectibleItemId"]) {
        let d: Value = http::post("https://apis.roblox.com/marketplace-items/v1/items/details", Some(&cookie), json!({ "itemIds": [cid] })).await?;
        let d = d.get(0).cloned().ok_or_else(|| anyhow!("Item is not for sale."))?;
        let price = i(&d["price"]);
        if price != expected_price {
            bail!("The price changed to R${price}. Nothing was bought.");
        }
        let r: Value = http::post(
            &format!("https://apis.roblox.com/marketplace-sales/v1/item/{cid}/purchase-item"),
            Some(&cookie),
            json!({
                "collectibleItemId": cid, "collectibleProductId": d["collectibleProductId"],
                "expectedCurrency": 1, "expectedPrice": expected_price,
                "expectedPurchaserId": uid.to_string(), "expectedPurchaserType": "User",
                "expectedSellerId": d["creatorId"], "expectedSellerType": d["creatorType"],
                "idempotencyKey": uuid::Uuid::new_v4().to_string()
            }),
        )
        .await?;
        if r["purchased"] != true {
            bail!("{}", opt_s(&r["errorMessage"]).or_else(|| opt_s(&r["purchaseResult"])).unwrap_or_else(|| "Roblox declined the purchase.".into()));
        }
        return Ok(format!("Bought {name} for R${expected_price}."));
    }
    let product = opt_u(&item["productId"]).ok_or_else(|| anyhow!("Item is not for sale."))?;
    let price = i(&item["price"]);
    if price != expected_price {
        bail!("The price changed to R${price}. Nothing was bought.");
    }
    let r: Value = http::post(
        &format!("https://economy.roblox.com/v1/purchases/products/{product}"),
        Some(&cookie),
        json!({ "expectedCurrency": 1, "expectedPrice": expected_price, "expectedSellerId": item["creatorTargetId"] }),
    )
    .await?;
    if r["purchased"] != true {
        bail!("{}", opt_s(&r["errorMsg"]).or_else(|| opt_s(&r["reason"])).unwrap_or_else(|| "Roblox declined the purchase.".into()));
    }
    Ok(format!("Bought {name} for R${expected_price}."))
}

// ── Trades ──────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
pub struct TradeSummary {
    pub id: u64,
    pub partner_id: u64,
    pub partner_name: String,
    pub partner_username: String,
    pub partner_headshot: Option<String>,
    pub created: String,
    pub expiration: String,
    pub status: String,
    pub is_active: bool,
}

/// kind: Inbound | Outbound | Completed | Inactive
pub async fn trades(kind: &str) -> Result<Vec<TradeSummary>> {
    let (_, cookie) = active()?;
    let v: Value = http::get(format!("https://trades.roblox.com/v1/trades/{kind}?limit=50&sortOrder=Desc"), Some(&cookie)).await?;
    let ids: Vec<u64> = arr(&v["data"]).iter().map(|t| u(&t["user"]["id"])).collect();
    let heads = thumbnails(Thumb::Headshot, &ids, "150x150").await;
    Ok(arr(&v["data"])
        .iter()
        .map(|t| {
            let pid = u(&t["user"]["id"]);
            TradeSummary {
                id: u(&t["id"]),
                partner_id: pid,
                partner_name: opt_s(&t["user"]["displayName"]).unwrap_or_else(|| s(&t["user"]["name"])),
                partner_username: s(&t["user"]["name"]),
                partner_headshot: heads.get(&pid).cloned(),
                created: s(&t["created"]),
                expiration: s(&t["expiration"]),
                status: s(&t["status"]),
                is_active: t["isActive"].as_bool().unwrap_or(false),
            }
        })
        .collect())
}

#[derive(Clone, Debug, Default)]
pub struct TradeItem {
    pub user_asset_id: u64,
    pub asset_id: u64,
    pub name: String,
    pub rap: i64,
    pub value: i64,
    pub serial: Option<u64>,
    pub thumbnail: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct TradeSide {
    pub user_id: u64,
    pub username: String,
    pub robux: i64,
    pub items: Vec<TradeItem>,
}

impl TradeSide {
    pub fn rap(&self) -> i64 {
        self.items.iter().map(|i| i.rap).sum()
    }
    pub fn value(&self) -> i64 {
        self.items.iter().map(|i| i.value).sum()
    }
}

#[derive(Clone, Debug, Default)]
pub struct TradeDetails {
    pub id: u64,
    pub status: String,
    pub mine: TradeSide,
    pub theirs: TradeSide,
}

pub async fn trade_details(trade_id: u64) -> Result<TradeDetails> {
    let (uid, cookie) = active()?;
    let v: Value = http::get(format!("https://trades.roblox.com/v1/trades/{trade_id}"), Some(&cookie)).await?;
    let offers = arr(&v["offers"]);
    let asset_ids: Vec<u64> = offers.iter().flat_map(|o| arr(&o["userAssets"]).iter().map(|a| u(&a["assetId"]))).collect();
    let (thumbs, values) = tokio::join!(thumbnails(Thumb::Asset, &asset_ids, "150x150"), item_values());
    let values = values.unwrap_or_default();
    let side = |o: &Value| TradeSide {
        user_id: u(&o["user"]["id"]),
        username: s(&o["user"]["name"]),
        robux: i(&o["robux"]),
        items: arr(&o["userAssets"])
            .iter()
            .map(|a| {
                let aid = u(&a["assetId"]);
                let rap = i(&a["recentAveragePrice"]);
                TradeItem {
                    user_asset_id: u(&a["id"]),
                    asset_id: aid,
                    name: s(&a["name"]),
                    rap,
                    value: values.get(&aid).map(|v| v.value).filter(|v| *v > 0).unwrap_or(rap),
                    serial: opt_u(&a["serialNumber"]),
                    thumbnail: thumbs.get(&aid).cloned(),
                }
            })
            .collect(),
    };
    let mine = offers.iter().find(|o| u(&o["user"]["id"]) == uid).or(offers.first()).map(side).unwrap_or_default();
    let theirs = offers.iter().find(|o| u(&o["user"]["id"]) != mine.user_id).map(side).unwrap_or_default();
    Ok(TradeDetails { id: trade_id, status: s(&v["status"]), mine, theirs })
}

/// action: accept | decline
pub async fn trade_action(trade_id: u64, action: &str) -> Result<()> {
    let (_, cookie) = active()?;
    http::post_ok(&format!("https://trades.roblox.com/v1/trades/{trade_id}/{action}"), Some(&cookie), Some(json!({}))).await
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Collectible {
    pub user_asset_id: u64,
    pub asset_id: u64,
    pub name: String,
    pub rap: i64,
    pub serial: Option<u64>,
    pub on_hold: bool,
    pub thumbnail: Option<String>,
}

pub async fn collectibles(of_user: Option<u64>) -> Result<Vec<Collectible>> {
    let (uid, cookie) = active()?;
    collectibles_with(of_user.unwrap_or(uid), &cookie).await
}

async fn collectibles_with(target: u64, cookie: &str) -> Result<Vec<Collectible>> {
    let mut data = vec![];
    let mut cursor = String::new();
    for _ in 0..10 {
        let v: Value = http::get(
            &format!(
                "https://inventory.roblox.com/v1/users/{target}/assets/collectibles?limit=100&sortOrder=Desc{}",
                if cursor.is_empty() { String::new() } else { format!("&cursor={}", enc(&cursor)) }
            ),
            Some(cookie),
        )
        .await?;
        data.extend(arr(&v["data"]).iter().cloned());
        cursor = s(&v["nextPageCursor"]);
        if cursor.is_empty() {
            break;
        }
    }
    let mut ids: Vec<u64> = data.iter().map(|a| u(&a["assetId"])).collect();
    ids.sort_unstable();
    ids.dedup();
    let thumbs = thumbnails(Thumb::Asset, &ids, "150x150").await;
    Ok(data
        .iter()
        .map(|a| {
            let aid = u(&a["assetId"]);
            Collectible {
                user_asset_id: u(&a["userAssetId"]),
                asset_id: aid,
                name: s(&a["name"]),
                rap: i(&a["recentAveragePrice"]),
                serial: opt_u(&a["serialNumber"]),
                on_hold: a["isOnHold"].as_bool().unwrap_or(false),
                thumbnail: thumbs.get(&aid).cloned(),
            }
        })
        .collect())
}

pub async fn send_trade(partner_id: u64, give: &[u64], receive: &[u64], give_robux: i64) -> Result<u64> {
    let (uid, cookie) = active()?;
    let can: Value = http::get(format!("https://trades.roblox.com/v1/users/{partner_id}/can-trade-with"), Some(&cookie)).await?;
    if can["canTrade"] != true {
        bail!("You can't trade with this user ({}).", s(&can["status"]));
    }
    let v: Value = http::post(
        "https://trades.roblox.com/v1/trades/send",
        Some(&cookie),
        json!({ "offers": [
            { "userId": partner_id, "userAssetIds": receive, "robux": 0 },
            { "userId": uid, "userAssetIds": give, "robux": give_robux.max(0) }
        ]}),
    )
    .await?;
    Ok(u(&v["id"]))
}

// ── Item values (Rolimons, third-party; no account data sent) ───────────────

#[derive(Clone, Debug, Default)]
pub struct ItemValue {
    pub name: String,
    pub acronym: String,
    pub rap: i64,
    pub value: i64,
    pub demand: i64,
    pub trend: i64,
    pub projected: bool,
    pub hyped: bool,
    pub rare: bool,
}

static VALUES: LazyLock<tokio::sync::Mutex<Option<(i64, std::sync::Arc<HashMap<u64, ItemValue>>)>>> =
    LazyLock::new(|| tokio::sync::Mutex::new(None));

pub async fn item_values() -> Result<std::sync::Arc<HashMap<u64, ItemValue>>> {
    let mut guard = VALUES.lock().await;
    if let Some((at, map)) = guard.as_ref() {
        if now_ms() - at < 10 * 60_000 {
            return Ok(map.clone());
        }
    }
    let v: Value = http::get("https://api.rolimons.com/items/v1/itemdetails", None).await?;
    let mut map = HashMap::new();
    if let Some(items) = v["items"].as_object() {
        for (id, x) in items {
            // [name, acronym, rap, value, default_value, demand, trend, projected, hyped, rare]
            let n = |k: usize| x[k].as_i64().unwrap_or(-1);
            map.insert(
                id.parse().unwrap_or(0),
                ItemValue {
                    name: s(&x[0]),
                    acronym: s(&x[1]),
                    rap: n(2).max(0),
                    value: if n(4) > 0 { n(4) } else { n(2).max(0) },
                    demand: n(5),
                    trend: n(6),
                    projected: n(7) == 1,
                    hyped: n(8) == 1,
                    rare: n(9) == 1,
                },
            );
        }
    }
    let map = std::sync::Arc::new(map);
    *guard = Some((now_ms(), map.clone()));
    Ok(map)
}

// ── Portfolio (daily snapshots of your limiteds) ────────────────────────────

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub day: String,
    pub rap: i64,
    pub value: i64,
    pub count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<BTreeMap<String, i64>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PortfolioStore {
    users: BTreeMap<String, Vec<Snapshot>>,
}

static PORTFOLIO: crate::store::JsonFile<PortfolioStore> = crate::store::JsonFile::new(|| crate::paths::root().join("portfolio.json"));

#[derive(Clone, Debug, Default)]
pub struct PortfolioItem {
    pub c: Collectible,
    pub value: i64,
}

#[derive(Clone, Debug, Default)]
pub struct Mover {
    pub asset_id: u64,
    pub name: String,
    pub thumbnail: Option<String>,
    pub value: i64,
    pub change: i64,
}

#[derive(Clone, Debug, Default)]
pub struct Portfolio {
    pub history: Vec<Snapshot>,
    pub gainers: Vec<Mover>,
    pub losers: Vec<Mover>,
    pub items: Vec<PortfolioItem>,
}

fn day_string(days_ago: i64) -> String {
    (chrono::Local::now() - chrono::Duration::days(days_ago)).format("%Y-%m-%d").to_string()
}

pub async fn portfolio() -> Result<Portfolio> {
    let (uid, _) = active()?;
    let raw = collectibles(None).await?;
    let vals = item_values().await.unwrap_or_default();
    let mut items: Vec<PortfolioItem> = raw
        .into_iter()
        .map(|c| {
            let value = vals.get(&c.asset_id).map(|v| v.value).filter(|v| *v > 0).unwrap_or(c.rap);
            PortfolioItem { c, value }
        })
        .collect();
    items.sort_by_key(|i| std::cmp::Reverse(i.value));
    let mut per_asset: BTreeMap<String, i64> = BTreeMap::new();
    for i in &items {
        *per_asset.entry(i.c.asset_id.to_string()).or_default() += i.value;
    }
    let today = day_string(0);
    let point = Snapshot {
        day: today.clone(),
        rap: items.iter().map(|i| i.c.rap).sum(),
        value: items.iter().map(|i| i.value).sum(),
        count: items.len(),
        items: Some(per_asset.clone()),
    };
    let cutoff = day_string(35);
    let st = PORTFOLIO.update(|st| {
        let hist = st.users.entry(uid.to_string()).or_default();
        hist.retain(|p| p.day != today);
        for p in hist.iter_mut() {
            if p.day < cutoff {
                p.items = None;
            }
        }
        hist.push(point.clone());
        let n = hist.len();
        if n > 730 {
            hist.drain(..n - 730);
        }
    });
    let history = st.users.get(&uid.to_string()).cloned().unwrap_or_default();
    let week_ago = day_string(7);
    let base = history
        .iter()
        .rev()
        .find(|p| p.day <= week_ago && p.items.is_some())
        .or_else(|| history.iter().find(|p| p.items.is_some() && p.day != today));
    let mut movers = vec![];
    if let Some(base_items) = base.and_then(|b| b.items.as_ref()) {
        let mut seen = std::collections::HashSet::new();
        for i in &items {
            if !seen.insert(i.c.asset_id) {
                continue;
            }
            let key = i.c.asset_id.to_string();
            let Some(before) = base_items.get(&key) else { continue };
            let change = per_asset[&key] - before;
            if change != 0 {
                movers.push(Mover { asset_id: i.c.asset_id, name: i.c.name.clone(), thumbnail: i.c.thumbnail.clone(), value: per_asset[&key], change });
            }
        }
    }
    let mut gainers: Vec<Mover> = movers.iter().filter(|m| m.change > 0).cloned().collect();
    gainers.sort_by_key(|m| std::cmp::Reverse(m.change));
    gainers.truncate(6);
    let mut losers: Vec<Mover> = movers.into_iter().filter(|m| m.change < 0).collect();
    losers.sort_by_key(|m| m.change);
    losers.truncate(6);
    Ok(Portfolio {
        history: history.into_iter().map(|p| Snapshot { items: None, ..p }).collect(),
        gainers,
        losers,
        items,
    })
}

// ── Tracked catalog items (price alerts) ────────────────────────────────────

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct TrackedItem {
    pub item_type: String,
    pub id: u64,
    pub name: String,
    pub thumbnail: Option<String>,
    pub price: Option<i64>,
    pub on_sale: bool,
    pub lowest: Option<i64>,
    pub target: Option<i64>,
    pub checked_at: Option<i64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PriceStore {
    items: Vec<TrackedItem>,
}

static PRICES: crate::store::JsonFile<PriceStore> = crate::store::JsonFile::new(|| crate::paths::root().join("prices.json"));

pub fn tracked_items() -> Vec<TrackedItem> {
    PRICES.get().items
}

pub fn track_item(item_type: &str, id: u64, name: &str, thumbnail: Option<String>) {
    PRICES.update(|p| {
        if !p.items.iter().any(|i| i.id == id && i.item_type == item_type) {
            p.items.push(TrackedItem { item_type: item_type.into(), id, name: name.into(), thumbnail, ..Default::default() });
        }
    });
}

pub fn untrack_item(item_type: &str, id: u64) {
    PRICES.update(|p| p.items.retain(|i| !(i.id == id && i.item_type == item_type)));
}

pub fn set_target(item_type: &str, id: u64, target: Option<i64>) {
    PRICES.update(|p| {
        if let Some(i) = p.items.iter_mut().find(|i| i.id == id && i.item_type == item_type) {
            i.target = target;
        }
    });
}

/// Refresh prices; with `notify`, alert on drops, targets and restocks.
pub async fn check_prices(notify: bool) -> Result<Vec<TrackedItem>> {
    let items = tracked_items();
    if items.is_empty() {
        return Ok(items);
    }
    let list: Vec<(String, u64)> = items.iter().map(|i| (i.item_type.clone(), i.id)).collect();
    let fresh: HashMap<(String, u64), Value> =
        raw_items(&list).await.unwrap_or_default().into_iter().map(|x| ((s(&x["itemType"]), u(&x["id"])), x)).collect();
    let alerts = notify && crate::settings::settings().price_alerts;
    let mut next = vec![];
    for it in items {
        let Some(d) = fresh.get(&(it.item_type.clone(), it.id)) else {
            next.push(it);
            continue;
        };
        let item = to_item(d, it.thumbnail.clone());
        let (price, on_sale) = (if item.off_sale { None } else { item.price }, !item.off_sale);
        let updated = TrackedItem {
            name: if item.name.is_empty() { it.name.clone() } else { item.name.clone() },
            price,
            on_sale,
            lowest: match (price, it.lowest) {
                (Some(p), Some(l)) => Some(p.min(l)),
                (Some(p), None) => Some(p),
                (None, l) => l,
            },
            checked_at: Some(now_ms()),
            ..it.clone()
        };
        if alerts && it.checked_at.is_some() {
            if on_sale && !it.on_sale {
                crate::events::notify("price", format!("{} is back on sale", updated.name), price.map(|p| format!("Now R$ {p}")).unwrap_or_default(), Some("marketplace"));
            } else if let (Some(p), Some(t)) = (price, it.target) {
                if p <= t && it.price.is_none_or(|old| old > t) {
                    crate::events::notify("price", format!("{} hit your price", updated.name), format!("Now R$ {p}"), Some("marketplace"));
                }
            } else if let (Some(p), Some(old)) = (price, it.price) {
                if p < old {
                    crate::events::notify("price", format!("{} got cheaper", updated.name), format!("R$ {old} → R$ {p}"), Some("marketplace"));
                }
            }
        }
        next.push(updated);
    }
    PRICES.set(PriceStore { items: next.clone() });
    Ok(next)
}

// ── Community funds ─────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
pub struct GroupFunds {
    pub group_id: u64,
    pub name: String,
    pub icon: Option<String>,
    pub can_manage: bool,
    pub funds: Option<i64>,
    pub pending: Option<i64>,
    pub revenue: [Option<i64>; 3],
    pub one_time_payouts: bool,
}

pub async fn group_funds() -> Result<Vec<GroupFunds>> {
    let (uid, cookie) = active()?;
    let roles: Value = http::get(format!("https://groups.roblox.com/v2/users/{uid}/groups/roles"), Some(&cookie)).await?;
    let cands: Vec<&Value> = arr(&roles["data"]).iter().filter(|g| u(&g["role"]["rank"]) >= 200 || u(&g["group"]["owner"]["userId"]) == uid).collect();
    let ids: Vec<u64> = cands.iter().map(|g| u(&g["group"]["id"])).collect();
    let icons = thumbnails(Thumb::GroupIcon, &ids, "150x150").await;
    let mut out = vec![];
    for g in cands {
        let id = u(&g["group"]["id"]);
        let name = s(&g["group"]["name"]);
        let Ok(funds) = http::get::<Value>(format!("https://economy.roblox.com/v1/groups/{id}/currency"), Some(&cookie)).await else {
            out.push(GroupFunds { group_id: id, name, icon: icons.get(&id).cloned(), ..Default::default() });
            continue;
        };
        let summary = |tf: &'static str| {
            let c = cookie.clone();
            async move { http::get::<Value>(format!("https://economy.roblox.com/v1/groups/{id}/revenue/summary/{tf}"), Some(&c)).await.ok() }
        };
        let (day, week, month, restriction) = tokio::join!(
            summary("Day"),
            summary("Week"),
            summary("Month"),
            http::get::<Value>(format!("https://groups.roblox.com/v1/groups/{id}/payout-restriction"), Some(&cookie)),
        );
        let total = |v: &Option<Value>| {
            v.as_ref().and_then(|v| v.as_object()).map(|o| o.iter().filter(|(k, _)| *k != "pendingRobux").map(|(_, x)| i(x).max(0)).sum())
        };
        out.push(GroupFunds {
            group_id: id,
            name,
            icon: icons.get(&id).cloned(),
            can_manage: true,
            funds: Some(i(&funds["robux"])),
            pending: month.as_ref().and_then(|m| m["pendingRobux"].as_i64()),
            revenue: [total(&day), total(&week), total(&month)],
            one_time_payouts: restriction.ok().and_then(|r| r["canUseOneTimePayout"].as_bool()).unwrap_or(true),
        });
    }
    Ok(out)
}

pub async fn group_payout(group_id: u64, username: &str, amount: i64, confirm: i64) -> Result<String> {
    let (_, cookie) = active()?;
    if amount <= 0 || amount != confirm {
        bail!("Amount not confirmed.");
    }
    let user = super::lookup_user(username).await?;
    let m: Value = http::get(format!("https://groups.roblox.com/v2/users/{}/groups/roles", user.user_id), None).await.unwrap_or_default();
    if !arr(&m["data"]).iter().any(|g| u(&g["group"]["id"]) == group_id) {
        bail!("@{} isn't a member of this community.", user.username);
    }
    let r = http::request(
        reqwest::Method::POST,
        &format!("https://groups.roblox.com/v1/groups/{group_id}/payouts"),
        http::Req::cookie(&cookie).json(json!({
            "PayoutType": "FixedAmount",
            "Recipients": [{ "recipientId": user.user_id, "recipientType": "User", "amount": amount }]
        })),
    )
    .await?;
    if r.ok() {
        return Ok(format!("Paid R$ {amount} to @{}.", user.username));
    }
    if r.header("rblx-challenge-id").is_some() {
        bail!("Roblox wants an extra verification step for this payout. Send it from roblox.com once; Ruvai can't complete that check.");
    }
    let v: Value = r.json().unwrap_or_default();
    bail!("{}", opt_s(&v["errors"][0]["message"]).unwrap_or_else(|| format!("Roblox declined the payout (status {}).", r.status.as_u16())))
}

// ── Account health ──────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
pub struct AccountHealth {
    pub user_id: u64,
    pub username: String,
    pub valid: bool,
    pub robux: Option<i64>,
    pub premium: Option<bool>,
    pub email_verified: Option<bool>,
    pub email: Option<String>,
    pub two_step: Option<bool>,
    pub pending_robux: Option<i64>,
    /// (count, rap, value)
    pub limiteds: Option<(usize, i64, i64)>,
    pub checked_at: i64,
}

fn mask_email(e: &str) -> String {
    match e.split_once('@') {
        Some((user, domain)) => {
            let keep: String = user.chars().take(2).collect();
            format!("{keep}{}@{domain}", "•".repeat(user.chars().count().saturating_sub(2).max(1)))
        }
        None => "•••".into(),
    }
}

pub async fn account_health(user_id: u64) -> Result<AccountHealth> {
    let cookie = ACCOUNTS.cookie_for(user_id).ok_or_else(|| anyhow!("Account not found."))?;
    let saved = ACCOUNTS.get(user_id).ok_or_else(|| anyhow!("Account not found."))?;
    let mut h = AccountHealth { user_id, username: saved.username, checked_at: now_ms(), ..Default::default() };
    match crate::auth::session_valid(&cookie).await {
        None => bail!("Couldn't reach Roblox."),
        Some(false) => {
            ACCOUNTS.update(user_id, |a| a.valid = false);
            return Ok(h);
        }
        Some(true) => ACCOUNTS.update(user_id, |a| a.valid = true),
    }
    h.valid = true;
    let c = Some(cookie.as_str());
    let (money, premium, email, two, totals, items) = tokio::join!(
        http::get::<Value>(format!("https://economy.roblox.com/v1/users/{user_id}/currency"), c),
        http::get::<Value>(format!("https://premiumfeatures.roblox.com/v1/users/{user_id}/validate-membership"), c),
        http::get::<Value>("https://accountsettings.roblox.com/v1/email", c),
        http::get::<Value>(format!("https://twostepverification.roblox.com/v1/users/{user_id}/configuration"), c),
        http::get::<Value>(format!("https://economy.roblox.com/v2/users/{user_id}/transaction-totals?timeFrame=Year&transactionType=summary"), c),
        collectibles_with(user_id, &cookie),
    );
    h.robux = money.ok().and_then(|m| m["robux"].as_i64());
    h.premium = premium.ok().and_then(|p| p.as_bool());
    if let Ok(e) = email {
        let addr = opt_s(&e["emailAddress"]);
        h.email_verified = Some(addr.is_some() && e["verified"] == true);
        h.email = addr.map(|a| mask_email(&a));
    }
    h.two_step = two.ok().map(|t| arr(&t["methods"]).iter().any(|m| m["enabled"] == true));
    h.pending_robux = totals.ok().and_then(|t| t["pendingRobuxTotal"].as_i64());
    if let Ok(items) = items {
        let vals = item_values().await.unwrap_or_default();
        let rap = items.iter().map(|i| i.rap).sum();
        let value = items.iter().map(|i| vals.get(&i.asset_id).map(|v| v.value).filter(|v| *v > 0).unwrap_or(i.rap)).sum();
        h.limiteds = Some((items.len(), rap, value));
    }
    Ok(h)
}
