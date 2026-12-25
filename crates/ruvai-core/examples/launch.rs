//! Launch one saved account from the terminal and report what its log says:
//! `RUVAI_ENGINE=ruvai-mac cargo run -p ruvai-core --example launch -- <username> [place id] [seconds]`
//! Without a username it lists the saved accounts' names. The client is closed
//! when the time is up; it is never rejoined.

use ruvai_core::accounts::ACCOUNTS;
use ruvai_core::instances::{self, LaunchRequest};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(name) = args.first() else {
        for a in ACCOUNTS.list() {
            println!("{} (session {})", a.username, if a.valid { "ok" } else { "expired" });
        }
        return Ok(());
    };
    let account = ACCOUNTS.list().into_iter().find(|a| a.username.eq_ignore_ascii_case(name));
    let account = account.ok_or_else(|| anyhow::anyhow!("no saved account called {name}"))?;
    let seconds = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(60);
    ruvai_core::paths::ensure_dirs()?;
    let req = LaunchRequest { user_id: account.user_id, target: args.get(1).cloned().unwrap_or_default(), ..Default::default() };
    let i = instances::launch(req, Arc::new(|p| println!("  {}", p.message))).await?;
    println!("started pid {} with {}", i.pid, i.engine.label());
    let start = Instant::now();
    let mut last = None;
    while start.elapsed() < Duration::from_secs(seconds) {
        // Leaves well before Ruvai's own crash rejoin (3 s) could start.
        let Some(now) = instances::get(i.pid) else {
            println!("{:>4}s closed by itself", start.elapsed().as_secs());
            return Ok(());
        };
        let line = format!("{:?} place {:?} location {:?} disconnect {:?}", now.status, now.place_id, now.location, now.disconnect_reason);
        if last.as_ref() != Some(&line) {
            println!("{:>4}s {line}", start.elapsed().as_secs());
            last = Some(line);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    println!("time is up: closing");
    instances::kill(i.pid);
    tokio::time::sleep(Duration::from_secs(2)).await;
    Ok(())
}
