//! ruvai-droid --apk <base.apk> --home <profile dir> --cache <dir>
//!             [--user-id <id> --username <name> --display-name <name>]
//!             [--overlay <mod files>]
//!             [roblox-player:… | roblox://…]
//!
//! Runs Roblox's Android app in a window for one account, as the Ruvai
//! launcher's "Ruvai Droid" engine. The launcher prepares the profile (the
//! account's session in its cookie store) and passes the same URI it gives
//! Sober; this turns it into the app's deep link.

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn main() {
    let mut args = std::env::args().skip(1);
    let (mut apk, mut home, mut cache, mut uri) = (None, None, None, None);
    let (mut user_id, mut username, mut display_name) = (None, None, None);
    let mut overlay = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--apk" => apk = args.next().map(std::path::PathBuf::from),
            "--home" => home = args.next().map(std::path::PathBuf::from),
            "--cache" => cache = args.next().map(std::path::PathBuf::from),
            "--overlay" => overlay = args.next().map(std::path::PathBuf::from),
            "--user-id" => user_id = args.next().and_then(|v| v.parse::<u64>().ok()),
            "--username" => username = args.next(),
            "--display-name" => display_name = args.next(),
            "-h" | "--help" => {
                eprintln!("usage: ruvai-droid --apk <base.apk> --home <profile dir> --cache <dir> [--user-id <id> --username <name> --display-name <name>] [--overlay <dir>] [roblox-player:… | roblox://…]");
                return;
            }
            _ => uri = Some(a),
        }
    }
    let (Some(apk), Some(home), Some(cache)) = (apk, home, cache) else {
        eprintln!("ruvai-droid: --apk, --home and --cache are needed (see --help)");
        std::process::exit(2);
    };
    let link = uri.as_deref().and_then(ruvai_droid::launch::deep_link);
    let account = user_id.zip(username).map(|(user_id, username)| ruvai_droid::launch::Account {
        user_id,
        display_name: display_name.unwrap_or_else(|| username.clone()),
        username,
    });
    let code = ruvai_droid::launch::run(&ruvai_droid::launch::Options { apk, home, cache, link, account, overlay });
    // The engine's threads don't wind down on their own.
    std::process::exit(code);
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn main() {
    eprintln!("ruvai-droid runs on x86-64 Linux only");
    std::process::exit(2);
}
