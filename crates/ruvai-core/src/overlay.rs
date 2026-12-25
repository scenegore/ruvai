//! Ruvai's end of the menu in the game (drawn by ruvai-fx): answers what the
//! menu asks over a socket only this user can open, and tells it where the
//! game is and what was notified. The account's session stays here.
//!
//! One JSON object a line: `{"ask": name, ...}` is answered with
//! `{"re": name, "ok": value}` or `{"re": name, "err": text}`.

use crate::api::{self, games, social};
use crate::events::{self, Event};
use crate::instances::{self, Instance, Status};
use crate::launch::Target;
use crate::{engine, regions};
use anyhow::{Context, Result, bail};
use futures::StreamExt;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{broadcast, mpsc};

static SOCKET: OnceLock<PathBuf> = OnceLock::new();

/// Where the game's menu reaches this Ruvai.
pub fn socket() -> Option<&'static Path> {
    SOCKET.get().map(|p| &**p)
}

/// Start answering. Needs the Tokio runtime entered.
pub fn start() {
    if let Err(e) = listen() {
        tracing::warn!("the menu in games won't have servers, friends and chat: {e:#}");
    }
}

fn listen() -> Result<()> {
    let dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").context("there's no XDG_RUNTIME_DIR")?);
    sweep(&dir);
    let path = dir.join(format!("ruvai-overlay-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let l = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    let _ = SOCKET.set(path);
    tokio::spawn(async move {
        loop {
            match l.accept().await {
                Ok((s, _)) => {
                    tokio::spawn(async move {
                        if let Some(pid) = s.peer_cred().ok().and_then(|c| c.pid()).and_then(|p| game_of(p as u32)) {
                            serve(s, pid).await;
                        }
                    });
                }
                Err(e) => {
                    tracing::warn!("the game menu's socket: {e}");
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                }
            }
        }
    });
    Ok(())
}

/// Sockets left by Ruvais that are gone.
fn sweep(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let pid = name.strip_prefix("ruvai-overlay-").and_then(|n| n.strip_suffix(".sock")).and_then(|p| p.parse::<u32>().ok());
        if pid.is_some_and(|p| !Path::new(&format!("/proc/{p}")).exists()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn parent(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name before it is in brackets and may hold anything.
    stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()
}

/// The client a process is, or belongs to. Anything else isn't answered.
fn game_of(mut pid: u32) -> Option<u32> {
    for _ in 0..5 {
        if instances::get(pid).is_some() {
            return Some(pid);
        }
        pid = parent(pid).filter(|p| *p > 1)?;
    }
    None
}

async fn serve(s: UnixStream, pid: u32) {
    let (from, mut to) = s.into_split();
    let (tx, mut rx) = mpsc::channel::<String>(64);
    tokio::spawn(async move {
        while let Some(line) = rx.recv().await {
            if to.write_all(line.as_bytes()).await.is_err() {
                break;
            }
        }
    });
    let news = tokio::spawn(tell(pid, tx.clone()));
    let mut from = BufReader::new(from);
    loop {
        let mut line = String::new();
        // Far longer than anything the menu asks.
        match (&mut from).take(64 * 1024).read_line(&mut line).await {
            Ok(n) if n > 0 && line.ends_with('\n') => {}
            _ => break,
        }
        let Ok(q) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(inst) = instances::get(pid) else { break };
        let tx = tx.clone();
        tokio::spawn(async move {
            let what = q["ask"].as_str().unwrap_or_default().to_string();
            let user = inst.user_id;
            let answer = if user == 0 { answer(&inst, &what, &q).await } else { api::as_user(user, answer(&inst, &what, &q)).await };
            let re = match &*what {
                "messages" => format!("messages {}", q["chat"].as_str().unwrap_or_default()),
                "join" | "follow" | "rejoin" | "hop" | "leave" => "do".into(),
                _ => what,
            };
            let _ = tx.send(line_of(&re, answer)).await;
        });
    }
    news.abort();
}

fn line_of(re: &str, answer: Result<Value>) -> String {
    let v = match answer {
        Ok(v) => json!({ "re": re, "ok": v }),
        Err(e) => json!({ "re": re, "err": e.to_string() }),
    };
    format!("{v}\n")
}

/// What the menu hears without asking.
async fn tell(pid: u32, tx: mpsc::Sender<String>) {
    let mut bus = events::subscribe();
    let mut last = Value::Null;
    loop {
        let Some(inst) = instances::get(pid) else { return };
        let now = game(&inst).await;
        if now != last {
            last = now.clone();
            if tx.send(line_of("game", Ok(now))).await.is_err() {
                return;
            }
        }
        loop {
            match bus.recv().await {
                Ok(Event::InstancesChanged) | Err(broadcast::error::RecvError::Lagged(_)) => break,
                Ok(Event::Notice(n)) => {
                    if tx.send(line_of("notice", Ok(json!({ "title": n.title, "body": n.body })))).await.is_err() {
                        return;
                    }
                }
                Ok(_) => {}
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    }
}

async fn game(i: &Instance) -> Value {
    let place = i.place_id.filter(|_| i.status == Status::InGame);
    let name = match place {
        Some(p) => games::place_meta(p).await.map(|m| m.name).unwrap_or_default(),
        None => String::new(),
    };
    json!({
        "user": i.username,
        "name": name,
        "place": place,
        "job": i.job_id.as_ref().filter(|_| place.is_some()),
        "location": i.location.as_ref().filter(|_| place.is_some()),
        "joined": i.joined_at.filter(|_| place.is_some()),
    })
}

/// Open the account's game again elsewhere. On its own, as the game that
/// asked closes on the way.
fn go(i: &Instance, to: Target) {
    let user = i.user_id;
    tokio::spawn(async move {
        if let Err(e) = instances::launch_target(user, Some(to), engine::no_progress()).await {
            events::notify("error", "Couldn't change servers", e.to_string(), None);
        }
    });
}

async fn answer(i: &Instance, what: &str, q: &Value) -> Result<Value> {
    let text = |k: &str| q[k].as_str().map(str::to_string).with_context(|| format!("`{k}` is missing"));
    let here = || i.place_id.context("You're not in a game.");
    let account = || if i.user_id == 0 { bail!("Ruvai doesn't know this game's account.") } else { Ok(()) };
    Ok(match what {
        "servers" => {
            let few = q["few"] == true;
            let (list, _) = games::servers(q["place"].as_u64().context("`place` is missing")?, None, few, false).await?;
            json!(
                list.iter()
                    .map(|s| {
                        let location = regions::known(&s.id).map(|l| l.label());
                        json!({ "id": s.id, "playing": s.playing, "max": s.max_players, "ping": s.ping, "fps": s.fps, "location": location })
                    })
                    .collect::<Vec<_>>()
            )
        }
        "regions" => {
            let place = q["place"].as_u64().context("`place` is missing")?;
            let (_, cookie) = api::active()?;
            let jobs: Vec<String> = api::arr(&q["jobs"]).iter().filter_map(|j| j.as_str()).take(20).map(str::to_string).collect();
            let found: Vec<(String, Result<Option<regions::Location>>)> = futures::stream::iter(jobs)
                .map(|j| {
                    let cookie = cookie.clone();
                    async move {
                        let l = regions::region_of(place, &j, &cookie).await;
                        (j, l)
                    }
                })
                .buffer_unordered(4)
                .collect()
                .await;
            if !found.is_empty() && found.iter().all(|f| f.1.is_err()) {
                bail!("Roblox didn't say where these are. Wait a moment and try again.");
            }
            // `null` for one that won't say; nothing for one to ask again.
            found.into_iter().filter_map(|(j, l)| Some((j, json!(l.ok()?.map(|l| l.label()))))).collect::<serde_json::Map<_, _>>().into()
        }
        "friends" => json!(
            social::friends()
                .await?
                .iter()
                .filter(|f| !matches!(f.info.presence, social::Presence::Offline | social::Presence::Invisible))
                .map(|f| {
                    let playing = f.info.presence == social::Presence::InGame;
                    let doing = if playing && !f.info.last_location.is_empty() { &f.info.last_location } else { f.info.presence.label() };
                    json!({ "id": f.user_id, "name": f.display_name, "doing": doing, "joinable": playing && f.info.place_id.is_some(), "job": f.info.game_id })
                })
                .collect::<Vec<_>>()
        ),
        "chats" => json!(
            social::conversations()
                .await?
                .iter()
                .map(|c| json!({ "id": c.id, "title": c.title, "group": c.is_group, "unread": c.unread, "preview": c.preview }))
                .collect::<Vec<_>>()
        ),
        "messages" => json!(
            social::chat_messages(&text("chat")?)
                .await?
                .iter()
                .map(|m| json!({ "text": m.content, "from": m.sender_name, "mine": m.mine }))
                .collect::<Vec<_>>()
        ),
        "send" => {
            social::send_chat(&text("chat")?, &text("text")?).await?;
            Value::Null
        }
        "read" => {
            social::mark_chat_read(&text("chat")?).await;
            Value::Null
        }
        "join" => {
            account()?;
            go(i, Target::server(q["place"].as_u64().context("`place` is missing")?, text("job")?));
            "Changing servers…".into()
        }
        "follow" => {
            account()?;
            go(i, Target::follow(q["user"].as_u64().context("`user` is missing")?));
            "Joining…".into()
        }
        "rejoin" => {
            account()?;
            let (user, place, job) = (i.user_id, here()?, i.job_id.clone());
            tokio::spawn(async move {
                if let Err(e) = instances::rejoin(user, place, job).await {
                    events::notify("error", "Couldn't rejoin", e.to_string(), None);
                }
            });
            "Rejoining…".into()
        }
        "hop" => {
            account()?;
            let place = here()?;
            let job = games::other_server(place, i.job_id.as_deref()).await?.context("No other server has room right now.")?;
            go(i, Target::server(place, job));
            "Changing servers…".into()
        }
        "leave" => {
            instances::kill(i.pid);
            "Closing…".into()
        }
        _ => bail!("This Ruvai doesn't know that yet. Update it."),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn strangers_get_no_answer() {
        assert!(parent(std::process::id()).is_some_and(|p| p > 0));
        listen().unwrap();
        let path = socket().unwrap();
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(path).unwrap().permissions()) & 0o777, 0o600);
        // This test isn't a game Ruvai started.
        let mut s = UnixStream::connect(path).await.unwrap();
        let _ = s.write_all(b"{\"ask\":\"friends\"}\n").await;
        let mut got = vec![];
        let _ = s.read_to_end(&mut got).await;
        assert!(got.is_empty());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn answers_are_one_line() {
        assert_eq!(line_of("send", Ok(Value::Null)), "{\"ok\":null,\"re\":\"send\"}\n");
        assert_eq!(line_of("do", Err(anyhow::anyhow!("a\nb"))).matches('\n').count(), 1);
    }
}
