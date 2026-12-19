//! Saved Roblox accounts (alts). Kept in one encrypted file; cookies never
//! leave this module except to make requests and get launch tickets.

use crate::{paths, vault};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Account {
    pub user_id: u64,
    pub username: String,
    pub display_name: String,
    pub alias: String,
    pub added_at: i64,
    pub last_used_at: Option<i64>,
    pub valid: bool,
    /// Free-form tags for grouping alts ("main", "trading", ...).
    pub tags: Vec<String>,
    /// Sort position in the account list.
    pub order: i64,
}

impl Default for Account {
    fn default() -> Self {
        Self {
            user_id: 0,
            username: String::new(),
            display_name: String::new(),
            alias: String::new(),
            added_at: now_ms(),
            last_used_at: None,
            valid: true,
            tags: vec![],
            order: 0,
        }
    }
}

impl Account {
    pub fn label(&self) -> &str {
        if self.alias.is_empty() { &self.username } else { &self.alias }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredAccount {
    #[serde(flatten)]
    pub account: Account,
    pub cookie: String,
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub struct AccountStore {
    list: Mutex<Option<Vec<StoredAccount>>>,
}

pub static ACCOUNTS: AccountStore = AccountStore { list: Mutex::new(None) };

impl AccountStore {
    fn with<R>(&self, f: impl FnOnce(&mut Vec<StoredAccount>) -> R) -> R {
        let mut guard = self.list.lock();
        if guard.is_none() {
            *guard = Some(load());
        }
        f(guard.as_mut().unwrap())
    }

    fn save(list: &[StoredAccount]) {
        match serde_json::to_vec(list) {
            Ok(json) => {
                if let Err(e) = vault::write_sealed(&paths::accounts(), &json) {
                    tracing::error!("could not save accounts: {e:#}");
                }
            }
            Err(e) => tracing::error!("could not encode accounts: {e}"),
        }
    }

    pub fn list(&self) -> Vec<Account> {
        self.with(|l| {
            let mut v: Vec<Account> = l.iter().map(|a| a.account.clone()).collect();
            v.sort_by_key(|a| (a.order, a.added_at));
            v
        })
    }

    pub fn get(&self, user_id: u64) -> Option<Account> {
        self.with(|l| l.iter().find(|a| a.account.user_id == user_id).map(|a| a.account.clone()))
    }

    pub fn has(&self, user_id: u64) -> bool {
        self.get(user_id).is_some()
    }

    pub fn cookie_for(&self, user_id: u64) -> Option<String> {
        self.with(|l| l.iter().find(|a| a.account.user_id == user_id).map(|a| a.cookie.clone()))
    }

    /// Add or refresh an account. Returns (account, was_already_saved).
    pub fn upsert(&self, user_id: u64, username: &str, display_name: &str, cookie: &str) -> (Account, bool) {
        self.with(|l| {
            let existed = if let Some(a) = l.iter_mut().find(|a| a.account.user_id == user_id) {
                a.account.username = username.into();
                a.account.display_name = display_name.into();
                a.account.valid = true;
                a.cookie = cookie.into();
                true
            } else {
                let order = l.iter().map(|a| a.account.order).max().unwrap_or(0) + 1;
                l.push(StoredAccount {
                    account: Account {
                        user_id,
                        username: username.into(),
                        display_name: display_name.into(),
                        order,
                        ..Default::default()
                    },
                    cookie: cookie.into(),
                });
                false
            };
            Self::save(l);
            (l.iter().find(|a| a.account.user_id == user_id).unwrap().account.clone(), existed)
        })
    }

    pub fn update(&self, user_id: u64, f: impl FnOnce(&mut Account)) {
        self.with(|l| {
            if let Some(a) = l.iter_mut().find(|a| a.account.user_id == user_id) {
                f(&mut a.account);
                Self::save(l);
            }
        })
    }

    pub fn set_cookie(&self, user_id: u64, cookie: &str) {
        self.with(|l| {
            if let Some(a) = l.iter_mut().find(|a| a.account.user_id == user_id) {
                a.cookie = cookie.into();
                a.account.valid = true;
                Self::save(l);
            }
        })
    }

    pub fn remove(&self, user_id: u64) {
        self.with(|l| {
            l.retain(|a| a.account.user_id != user_id);
            Self::save(l);
        })
    }

    /// Move an account up (-1) or down (+1) in the list.
    pub fn reorder(&self, user_id: u64, delta: i32) {
        self.with(|l| {
            l.sort_by_key(|a| (a.account.order, a.account.added_at));
            if let Some(i) = l.iter().position(|a| a.account.user_id == user_id) {
                let j = i as i64 + delta as i64;
                if j >= 0 && (j as usize) < l.len() {
                    l.swap(i, j as usize);
                }
            }
            for (n, a) in l.iter_mut().enumerate() {
                a.account.order = n as i64;
            }
            Self::save(l);
        })
    }

    /// Raw records (with cookies), only for an encrypted backup.
    pub fn export_all(&self) -> Vec<StoredAccount> {
        self.with(|l| l.clone())
    }

    /// Merge accounts from a backup (the backup's cookie wins for the same user).
    pub fn import_all(&self, incoming: Vec<StoredAccount>) -> usize {
        self.with(|l| {
            let mut n = 0;
            for a in incoming {
                if a.account.user_id == 0 || a.cookie.is_empty() {
                    continue;
                }
                if let Some(cur) = l.iter_mut().find(|x| x.account.user_id == a.account.user_id) {
                    let keep_tags = std::mem::take(&mut cur.account.tags);
                    *cur = a;
                    if cur.account.tags.is_empty() {
                        cur.account.tags = keep_tags;
                    }
                } else {
                    l.push(a);
                }
                n += 1;
            }
            Self::save(l);
            n
        })
    }
}

fn load() -> Vec<StoredAccount> {
    let path = paths::accounts();
    let Ok(raw) = std::fs::read(&path) else { return vec![] };
    match vault::open(&raw).and_then(|j| Ok(serde_json::from_slice::<Vec<StoredAccount>>(&j)?)) {
        Ok(v) => v,
        Err(e) => {
            // Unreadable (other user / machine / lost key). Keep the file aside.
            tracing::error!("accounts file unreadable: {e:#}");
            let _ = std::fs::rename(&path, path.with_extension(format!("unreadable-{}", now_ms())));
            vec![]
        }
    }
}
