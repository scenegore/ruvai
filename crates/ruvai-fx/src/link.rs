//! The line to Ruvai, which knows where the server is, what other servers
//! there are, who's online and what they write. It answers over a socket of
//! its own, so no account's session ever comes into the game's process.
//!
//! One JSON object a line. We send `{"ask": name, ...}`; Ruvai sends
//! `{"re": name, "ok": value}` or `{"re": name, "err": text}`, and `game` and
//! `notice` without being asked.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, MutexGuard, Once};
use std::time::Duration;

struct Shared {
    out: Option<Sender<String>>,
    got: Vec<(String, Result<Value, String>)>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared { out: None, got: vec![] });

fn shared() -> MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Connect in the background, and again whenever it's lost.
pub fn start() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let Some(path) = std::env::var_os("RUVAI_OVERLAY_SOCKET") else { return };
        let _ = std::thread::Builder::new().name("ruvai-overlay".into()).spawn(move || {
            loop {
                if let Ok(s) = UnixStream::connect(&path) {
                    talk(s);
                    shared().out = None;
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        });
    });
}

fn talk(s: UnixStream) {
    let Ok(mut to) = s.try_clone() else { return };
    let (tx, rx): (_, Receiver<String>) = channel();
    let writer = std::thread::spawn(move || {
        for line in rx {
            if to.write_all(line.as_bytes()).is_err() {
                break;
            }
        }
    });
    shared().out = Some(tx);
    for line in BufReader::new(s).lines() {
        let Ok(line) = line else { break };
        let Ok(mut v) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(re) = v["re"].as_str().map(str::to_string) else { continue };
        let answer = match v["err"].as_str() {
            Some(e) => Err(e.to_string()),
            None => Ok(v["ok"].take()),
        };
        let mut s = shared();
        // Nobody may be drawing for a while, as during loading.
        if s.got.len() < 256 {
            s.got.push((re, answer));
        }
    }
    // Ends the writer.
    shared().out = None;
    let _ = writer.join();
}

pub fn connected() -> bool {
    shared().out.is_some()
}

/// Whether it could be sent.
pub fn ask(what: &str, mut with: Value) -> bool {
    if !with.is_object() {
        with = json!({});
    }
    with["ask"] = what.into();
    shared().out.as_ref().is_some_and(|o| o.send(format!("{with}\n")).is_ok())
}

pub fn take() -> Vec<(String, Result<Value, String>)> {
    std::mem::take(&mut shared().got)
}
