//! The app's cookie store, so a sign-in survives a restart.
//!
//! On a phone the engine's cookies are mirrored into Android's cookie store:
//! when the engine calls `MainGameActivity.syncCookiesFromEngine()` the app
//! reads `NativeSettingsInterface.nativeGetCookiesInNetscapeFormat(url)` and
//! keeps each `roblox.com` cookie as `name=value` (`oj.a0`); at the next
//! start it hands them back with `nativeSetMultipleCookies(url, "a=b; c=d")`
//! (`og.k0`). Here the store is a file in the app's files directory, readable
//! only by the user (it holds the session).

use std::path::{Path, PathBuf};

/// The site the app keeps cookies for (`og.k0.c()`).
pub const URL: &str = "https://www.roblox.com";
const DOMAIN: &str = "roblox.com";
/// Cookies the app never copies (`oj.x`).
const SKIPPED: [&str; 2] = ["RBXThemeOverride", "RBXHideThemeSetting"];

/// `roblox.com` cookies from the engine's Netscape-format list (lines
/// joined by `;`: domain, subdomains, path, secure, expiry, name[, value]).
pub fn from_netscape(list: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in list.split(';') {
        let f: Vec<&str> = line.trim().split('\t').collect();
        if f.len() != 7 && f.len() != 6 {
            continue;
        }
        if !f[0].ends_with(DOMAIN) || SKIPPED.contains(&f[5]) {
            continue;
        }
        let value = f.get(6).copied().unwrap_or("");
        out.retain(|(n, _)| n != f[5]);
        out.push((f[5].to_string(), value.to_string()));
    }
    out
}

/// The `Cookie:`-style string the app gives the engine at start.
pub fn header(cookies: &[(String, String)]) -> String {
    cookies.iter().map(|(n, v)| format!("{n}={v}")).collect::<Vec<_>>().join("; ")
}

pub fn path(files_dir: &Path) -> PathBuf {
    files_dir.join("ruvai_cookies.json")
}

pub fn load(files_dir: &Path) -> Vec<(String, String)> {
    std::fs::read(path(files_dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Save, readable and writable by the user only.
pub fn save(files_dir: &Path, cookies: &[(String, String)]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let p = path(files_dir);
    let tmp = p.with_extension("tmp");
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    f.write_all(&serde_json::to_vec(cookies).map_err(std::io::Error::other)?)?;
    f.sync_all()?;
    std::fs::rename(tmp, p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_roblox_cookies_as_the_app_does() {
        let list = ".roblox.com\tTRUE\t/\tTRUE\t0\t.ROBLOSECURITY\tsecret;\
                    .roblox.com\tTRUE\t/\tFALSE\t0\tRBXThemeOverride\tdark;\
                    .example.com\tTRUE\t/\tFALSE\t0\tother\tx;\
                    www.roblox.com\tFALSE\t/\tFALSE\t0\tRBXEventTrackerV2\ta=b;\
                    bad line;\
                    .roblox.com\tTRUE\t/\tFALSE\t0\tempty";
        let c = from_netscape(list);
        assert_eq!(header(&c), ".ROBLOSECURITY=secret; RBXEventTrackerV2=a=b; empty=");
    }

    #[test]
    fn store_round_trips_privately() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ruvai-cookies-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let c = vec![("a".to_string(), "1".to_string())];
        save(&dir, &c).unwrap();
        assert_eq!(load(&dir), c);
        assert_eq!(std::fs::metadata(path(&dir)).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
