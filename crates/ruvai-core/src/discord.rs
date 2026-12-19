//! Minimal Discord Rich Presence client over Discord's local IPC socket.
//! Frame = i32 opcode, i32 length (little endian), UTF-8 JSON payload.
//!
//! Linux also looks in the Flatpak / Snap Discord socket locations.

use parking_lot::Mutex;
use std::io::{Read, Write};
use std::time::Duration;

/// The public "Roblox" application Bloxstrap-family launchers share.
pub const DEFAULT_APP_ID: &str = "1005469189907173486";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Presence {
    pub details: Option<String>,
    pub state: Option<String>,
    pub start: Option<i64>,
    pub large_image: Option<String>,
    pub large_text: Option<String>,
    pub buttons: Vec<(String, String)>,
}

#[cfg(unix)]
type Conn = std::os::unix::net::UnixStream;
#[cfg(windows)]
type Conn = std::fs::File;

struct Client {
    conn: Option<Conn>,
    app_id: String,
    last: Option<Presence>,
}

static CLIENT: Mutex<Client> = Mutex::new(Client { conn: None, app_id: String::new(), last: None });

#[cfg(unix)]
fn candidates() -> Vec<std::path::PathBuf> {
    let mut bases = vec![];
    for var in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
        if let Ok(v) = std::env::var(var) {
            bases.push(std::path::PathBuf::from(v));
        }
    }
    bases.push("/tmp".into());
    let mut out = vec![];
    for b in bases {
        for sub in ["", "app/com.discordapp.Discord", "app/com.discordapp.DiscordCanary", "snap.discord", ".flatpak/dev.vencord.Vesktop/xdg-run"] {
            for i in 0..10 {
                out.push(b.join(sub).join(format!("discord-ipc-{i}")));
            }
        }
    }
    out
}

fn connect() -> Option<Conn> {
    #[cfg(unix)]
    {
        for p in candidates() {
            if let Ok(s) = std::os::unix::net::UnixStream::connect(&p) {
                let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
                return Some(s);
            }
        }
        None
    }
    #[cfg(windows)]
    {
        for i in 0..10 {
            if let Ok(f) = std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\?\pipe\discord-ipc-{i}")) {
                return Some(f);
            }
        }
        None
    }
}

fn frame(op: i32, payload: &serde_json::Value) -> Vec<u8> {
    let json = payload.to_string().into_bytes();
    let mut v = Vec::with_capacity(8 + json.len());
    v.extend_from_slice(&op.to_le_bytes());
    v.extend_from_slice(&(json.len() as i32).to_le_bytes());
    v.extend(json);
    v
}

fn read_frame(c: &mut Conn) -> Option<String> {
    let mut h = [0u8; 8];
    c.read_exact(&mut h).ok()?;
    let len = i32::from_le_bytes(h[4..8].try_into().ok()?) as usize;
    let mut body = vec![0u8; len.min(1 << 20)];
    c.read_exact(&mut body).ok()?;
    Some(String::from_utf8_lossy(&body).into_owned())
}

fn open(app_id: &str) -> Option<Conn> {
    let mut c = connect()?;
    c.write_all(&frame(0, &serde_json::json!({ "v": 1, "client_id": app_id }))).ok()?;
    let ready = read_frame(&mut c)?;
    ready.contains("READY").then_some(c)
}

fn activity_json(p: &Presence) -> serde_json::Value {
    let cut = |s: &Option<String>| s.as_ref().map(|s| s.chars().take(128).collect::<String>());
    let mut a = serde_json::json!({});
    if let Some(d) = cut(&p.details) {
        a["details"] = d.into();
    }
    if let Some(s) = cut(&p.state) {
        a["state"] = s.into();
    }
    if let Some(t) = p.start {
        a["timestamps"] = serde_json::json!({ "start": t / 1000 });
    }
    if let Some(img) = &p.large_image {
        a["assets"] = serde_json::json!({ "large_image": img, "large_text": cut(&p.large_text) });
    }
    if !p.buttons.is_empty() {
        a["buttons"] =
            p.buttons.iter().take(2).map(|(l, u)| serde_json::json!({ "label": l, "url": u })).collect::<Vec<_>>().into();
    }
    a
}

/// Set (or clear with None) the presence. Blocking; call off the UI thread.
pub fn set(app_id: &str, p: Option<Presence>) {
    let mut c = CLIENT.lock();
    if c.app_id != app_id {
        c.conn = None;
        c.app_id = app_id.to_string();
        c.last = None;
    }
    if c.last == p && c.conn.is_some() {
        return;
    }
    for _ in 0..2 {
        if c.conn.is_none() {
            if p.is_none() {
                return;
            }
            c.conn = open(app_id);
            if c.conn.is_none() {
                return; // Discord isn't running
            }
        }
        let activity = p.as_ref().map(activity_json).unwrap_or(serde_json::Value::Null);
        let msg = serde_json::json!({
            "cmd": "SET_ACTIVITY",
            "args": { "pid": std::process::id(), "activity": activity },
            "nonce": uuid::Uuid::new_v4().to_string(),
        });
        let conn = c.conn.as_mut().unwrap();
        if conn.write_all(&frame(1, &msg)).is_ok() && read_frame(conn).is_some() {
            c.last = p.clone();
            return;
        }
        c.conn = None;
    }
}
