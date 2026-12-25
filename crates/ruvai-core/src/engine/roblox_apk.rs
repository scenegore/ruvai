//! Ruvai's own copy of Roblox's Android app, which Ruvai Droid runs.
//!
//! * Where from: APKPure's mirror of the Google Play release, asking for
//!   x86-64 builds (a universal APK with `lib/x86_64/libroblox.so`, or an
//!   XAPK bundle of base + splits). A Roblox APK or XAPK can also be
//!   installed from a file, and the copy Sober downloaded is taken over
//!   once if there is one, so nobody downloads it twice.
//! * Trust: nothing is installed unless every APK in it passes
//!   [`apksig::verify_roblox`] (Roblox's signing key, pinned) and its
//!   manifest says `com.roblox.client`. The mirror is only a transport.
//! * Updates: checked when Ruvai starts and every few hours after, then
//!   downloaded and installed in the background (Settings › "Update Roblox
//!   automatically"). A game that's running keeps the files it started with;
//!   the next launch uses the new version.
//!   Google Play's page is asked for its version too: the mirror can trail it,
//!   and then Settings offers APKMirror's page. That is opened in the browser
//!   (the site doesn't allow automated downloads) and installed from file.
//! * Layout: `Roblox/<version>/base.apk` (+ `split_*.apk`), and
//!   `Roblox/current.json` naming the version to run. The previous version
//!   is kept so a bad update can be rolled back.

use super::{Progress, ProgressFn, apksig};
use crate::{paths, settings};
use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

pub const PACKAGE: &str = "com.roblox.client";
/// SHA-1 of Roblox's signing certificate, as APKPure lists it (a quick
/// filter only: the signature check is what counts).
const ROBLOX_CERT_SHA1: &str = "f450e842186fe75cfeb0ad887ea95f8d98383b38";
const APKPURE_VERSIONS: &str = "https://api.pureapk.com/m/v3/cms/app_version?hl=en-US&package_name=";
const PLAY_PAGE: &str = "https://play.google.com/store/apps/details?hl=en&gl=US&id=";
/// Roblox's builds on APKMirror, for downloading by hand.
pub const APKMIRROR_PAGE: &str = "https://www.apkmirror.com/apk/roblox-corporation/roblox/";
/// How often a running Ruvai checks again.
const RECHECK: std::time::Duration = std::time::Duration::from_secs(6 * 3600);

pub fn root() -> PathBuf {
    paths::root().join("Roblox")
}

fn current_file() -> PathBuf {
    root().join("current.json")
}

/// The installed version.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    pub version: String,
    pub code: u32,
    /// Where it came from ("APKPure", "a file", "Sober's download").
    pub source: String,
    pub installed_at: i64,
    /// The version before this one, kept for rolling back.
    #[serde(default)]
    pub previous: Option<String>,
    /// Rolled back from this version: updates up to it are skipped.
    #[serde(default)]
    pub skip_through: Option<String>,
}

impl Installed {
    pub fn dir(&self) -> PathBuf {
        root().join(&self.version)
    }
    pub fn apk(&self) -> PathBuf {
        self.dir().join("base.apk")
    }
    /// The base APK and its splits.
    pub fn apks(&self) -> Vec<PathBuf> {
        version_apks(&self.version)
    }
}

fn version_apks(version: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(root().join(version))
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "apk")).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// What's installed now, if anything.
pub fn installed() -> Option<Installed> {
    let i: Installed = serde_json::from_slice(&std::fs::read(current_file()).ok()?).ok()?;
    i.apk().is_file().then_some(i)
}

/// Compare dotted versions numerically (2.750.2046 > 2.749.1427).
pub fn compare(a: &str, b: &str) -> Ordering {
    let parts = |s: &str| s.split('.').map(|p| p.trim().parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    let (a, b) = (parts(a), parts(b));
    for i in 0..a.len().max(b.len()) {
        match a.get(i).unwrap_or(&0).cmp(b.get(i).unwrap_or(&0)) {
            Ordering::Equal => continue,
            o => return o,
        }
    }
    Ordering::Equal
}

// ── Status, for the UI ──────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
pub struct UpdateStatus {
    pub checking: bool,
    /// (version, bytes done, bytes total) while downloading.
    pub downloading: Option<(String, u64, u64)>,
    /// Verifying and installing a download.
    pub installing: Option<String>,
    /// The newest version the mirror offers, from the last check.
    pub latest: Option<String>,
    /// The version on Google Play, from the last check that could read it.
    pub play: Option<String>,
    pub last_check: Option<i64>,
    pub error: Option<String>,
    /// How the mods fit the installed version (after each install, or
    /// when Settings asks).
    pub mods: Option<ModReport>,
}

/// How the current mods fit the installed Roblox.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModReport {
    pub version: String,
    pub check: super::mods::ModCheck,
    /// Mod files that replaced a Roblox file in the previous version but
    /// have nothing to replace in this one: the update moved or renamed it.
    pub lost: Vec<String>,
    pub previous: Option<String>,
    /// Files in the user's Mods folder that match nothing in this version
    /// (and didn't in the previous one either): misnamed or misplaced.
    #[serde(default)]
    pub stray: Vec<String>,
}

/// Build the mod set for the installed version (generating its icon
/// recolours if needed) and check it against this and the previous
/// version's files.
pub fn mod_report() -> Result<Option<ModReport>> {
    let Some(cur) = installed() else { return Ok(None) };
    let set = super::mods::collect_for_apk(&settings::settings(), &cur.apk(), &cur.version);
    let assets = super::mods::apk_assets(&cur.apks())?;
    let check = super::mods::check(&set, &assets);
    let prev = cur.previous.clone().filter(|v| root().join(v).join("base.apk").is_file());
    let lost = match &prev {
        Some(v) => {
            let before = super::mods::apk_assets(&version_apks(v))?;
            check.unmatched.iter().filter(|rel| before.contains(*rel)).cloned().collect()
        }
        None => vec![],
    };
    let user = paths::mods();
    let stray = check.unmatched.iter().filter(|rel| !lost.contains(rel) && user.join(rel).is_file()).cloned().collect();
    let report = ModReport { version: cur.version.clone(), check, lost, previous: prev, stray };
    STATUS.lock().mods = Some(report.clone());
    Ok(Some(report))
}

/// After an install: mods ready for the new version, and how they fit.
fn after_install(i: &Installed) {
    match mod_report() {
        Ok(Some(r)) if !r.lost.is_empty() => tracing::warn!("Roblox {}: {} mod files no longer match anything: {:?}", i.version, r.lost.len(), r.lost),
        Ok(_) => {}
        Err(e) => tracing::warn!("couldn't check mods against Roblox {}: {e:#}", i.version),
    }
}

static STATUS: LazyLock<Mutex<UpdateStatus>> = LazyLock::new(Default::default);
/// One download or install at a time.
static BUSY: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(Default::default);

pub fn status() -> UpdateStatus {
    STATUS.lock().clone()
}

pub fn busy() -> bool {
    let s = STATUS.lock();
    s.checking || s.downloading.is_some() || s.installing.is_some()
}

// ── The mirror ──────────────────────────────────────────────────────────────

/// A version the mirror offers.
#[derive(Clone, Debug, PartialEq)]
pub struct Remote {
    pub version: String,
    pub url: String,
    /// Bytes, when the mirror says.
    pub size: u64,
    /// An XAPK bundle (base + splits) rather than one APK.
    pub xapk: bool,
}

/// APKPure's version list is protobuf; like EFF's apkeep, read the few
/// fields needed by pattern: `<version>:(<cert sha1>` starts each version,
/// and its download link (`APKJ`/`XAPKJ` then the URL) follows.
pub fn parse_apkpure(body: &[u8]) -> Vec<Remote> {
    static VERSION: LazyLock<regex::bytes::Regex> = LazyLock::new(|| regex::bytes::Regex::new(r"([0-9]+(?:\.[0-9]+)+):\(([0-9a-f]{40})").unwrap());
    static LINK: LazyLock<regex::bytes::Regex> =
        LazyLock::new(|| regex::bytes::Regex::new(r"(?s-u)(X?APKJ)..(https://[-a-zA-Z0-9.]{1,256}/[-a-zA-Z0-9()@:%_+.~#?&/=]*)").unwrap());
    let starts: Vec<_> = VERSION.captures_iter(body).map(|c| (c.get(0).unwrap().start(), c)).collect();
    let mut out = vec![];
    for (i, (start, c)) in starts.iter().enumerate() {
        if &c[2] != ROBLOX_CERT_SHA1.as_bytes() {
            continue;
        }
        let end = starts.get(i + 1).map(|(s, _)| *s).unwrap_or(body.len());
        let Some(l) = LINK.captures(&body[*start..end]) else { continue };
        let url = String::from_utf8_lossy(&l[2]).into_owned();
        let size = link_meta(&url, "s").and_then(|s| s.parse().ok()).unwrap_or(0);
        out.push(Remote { version: String::from_utf8_lossy(&c[1]).into_owned(), url, size, xapk: &l[1] == b"XAPKJ" });
    }
    out
}

/// A field from the link's `c=` parameter (base64 of `dev=…&s=<size>&vn=…`).
fn link_meta(url: &str, key: &str) -> Option<String> {
    use base64::Engine;
    let c = url::Url::parse(url).ok()?.query_pairs().find(|(k, _)| k == "c")?.1.into_owned();
    let b64 = c.rsplit('|').next()?.trim_end_matches('=');
    let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(b64).or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(b64)).ok()?;
    url::form_urlencoded::parse(&raw).find(|(k, _)| k == key).map(|(_, v)| v.into_owned())
}

/// The newest x86-64 build the mirror has.
pub async fn latest() -> Result<Remote> {
    let res = crate::http::DOWNLOAD
        .get(format!("{APKPURE_VERSIONS}{PACKAGE}"))
        .header("x-cv", "3172501")
        .header("x-sv", "29")
        .header("x-abis", "x86_64")
        .header("x-gp", "1")
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .context("couldn't reach APKPure")?;
    if !res.status().is_success() {
        bail!("APKPure answered {}", res.status());
    }
    let body = res.bytes().await?;
    parse_apkpure(&body).into_iter().max_by(|a, b| compare(&a.version, &b.version)).context("APKPure didn't list a Roblox x86-64 build")
}

// ── Google Play's version ───────────────────────────────────────────────────

/// The app's version in its Play page's data: `[[["2.750.2046"]],[[[36]],…`
/// (version, then target SDK). Reviews name versions too, in another shape.
fn parse_play(html: &str) -> Option<String> {
    static VERSION: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r#"\[\[\["([0-9]+(?:\.[0-9]+)+)"\]\],\[\[\[[0-9]+\]\]"#).unwrap());
    Some(VERSION.captures(html)?[1].to_string())
}

async fn play_version() -> Result<String> {
    let res = crate::http::DOWNLOAD.get(format!("{PLAY_PAGE}{PACKAGE}")).timeout(std::time::Duration::from_secs(30)).send().await?.error_for_status()?;
    parse_play(&res.text().await?).context("Google Play's page didn't name a version")
}

impl UpdateStatus {
    /// Google Play's version, when it's newer than both the installed one and
    /// the mirror's (so no update will bring it yet) and wasn't rolled back.
    pub fn only_on_play(&self, installed: Option<&Installed>) -> Option<&str> {
        let play = self.play.as_deref()?;
        let have = [self.latest.as_deref(), installed.map(|i| i.version.as_str()), installed.and_then(|i| i.skip_through.as_deref())];
        have.into_iter().flatten().all(|v| compare(play, v) == Ordering::Greater).then_some(play)
    }
}

// ── Installing ──────────────────────────────────────────────────────────────

fn zip_names(p: &Path) -> Result<Vec<String>> {
    let f = std::fs::File::open(p)?;
    let z = zip::ZipArchive::new(std::io::BufReader::new(f)).with_context(|| format!("{} isn't a zip", p.display()))?;
    Ok(z.file_names().filter_map(|s| s.ok().map(|s| s.to_string())).collect())
}

/// Verify a set of APKs (base + splits) and make them the installed
/// version. The files are moved (or copied) out of `apks`.
fn install_set(apks: &[PathBuf], source: &str) -> Result<Installed> {
    // Splits carry only the version code: the base names the version, and
    // every APK must have the same code.
    let mut code: Option<u32> = None;
    let (mut base, mut keep) = (None::<(PathBuf, String)>, vec![]);
    let mut has_engine = false;
    for apk in apks {
        apksig::verify_roblox(apk).with_context(|| format!("{} failed Roblox's signature check", apk.file_name().unwrap_or_default().to_string_lossy()))?;
        let info = ruvai_droid::manifest::read(apk).map_err(anyhow::Error::msg)?;
        if info.package != PACKAGE {
            bail!("{} is {}, not Roblox", apk.display(), info.package);
        }
        match code {
            Some(c) if c != info.version_code => bail!("the APKs are from different versions (codes {c} and {})", info.version_code),
            Some(_) => {}
            None => code = Some(info.version_code),
        }
        let names = zip_names(apk)?;
        let engine = names.iter().any(|n| n == "lib/x86_64/libroblox.so");
        has_engine |= engine;
        if info.split.is_none() {
            if info.version_name.is_empty() {
                bail!("{} has no version", apk.display());
            }
            if base.replace((apk.clone(), info.version_name)).is_some() {
                bail!("more than one base APK");
            }
        } else if engine || names.iter().any(|n| n.starts_with("assets/")) {
            // Splits the runtime reads: the engine's and any with assets.
            // Other devices' and languages' splits are left out.
            keep.push((apk.clone(), engine));
        }
    }
    let code = code.context("no APKs to install")?;
    let (base, version) = base.context("no base APK (only splits)")?;
    if !has_engine {
        bail!("Roblox {version} has no x86-64 engine (lib/x86_64/libroblox.so): it's an ARM-only build");
    }

    let root = root();
    std::fs::create_dir_all(&root)?;
    let staging = root.join(format!(".staging-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;
    let place = |from: &Path, name: &str| -> Result<()> {
        let to = staging.join(name);
        if std::fs::rename(from, &to).is_err() {
            std::fs::copy(from, &to).with_context(|| format!("couldn't copy {}", from.display()))?;
        }
        Ok(())
    };
    place(&base, "base.apk")?;
    for (i, (apk, engine)) in keep.iter().enumerate() {
        place(apk, &if *engine { "split_config.x86_64.apk".to_string() } else { format!("split_{i}.apk") })?;
    }
    std::fs::write(staging.join("source"), source)?;
    let dest = root.join(&version);
    let _ = std::fs::remove_dir_all(&dest);
    std::fs::rename(&staging, &dest)?;

    let old = installed();
    let now = chrono::Utc::now().timestamp_millis();
    let previous = old.as_ref().filter(|o| o.version != version).map(|o| o.version.clone()).or_else(|| old.as_ref().and_then(|o| o.previous.clone()));
    let new = Installed { version, code, source: source.into(), installed_at: now, previous, skip_through: old.and_then(|o| o.skip_through) };
    crate::store::write_json_atomic(&current_file(), &new)?;
    prune(&new);
    after_install(&new);
    Ok(new)
}

/// Remove versions other than the current and previous one, and their
/// unpacked copies in the runtime's cache.
fn prune(keep: &Installed) {
    let Ok(rd) = std::fs::read_dir(root()) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let kept = name == keep.version || keep.previous.as_deref() == Some(name.as_str());
        if e.path().is_dir() && !kept && !name.starts_with('.') {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    prune_unpacked(keep);
}

/// Unpacked copies of versions that aren't kept. Skipped while a game runs:
/// its asset view points into its copy.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn prune_unpacked(keep: &Installed) {
    if !crate::instances::list().is_empty() {
        return;
    }
    let keys: Vec<String> = std::iter::once(keep.version.as_str())
        .chain(keep.previous.as_deref())
        .map(|v| root().join(v).join("base.apk"))
        .filter(|apk| apk.is_file())
        .map(|apk| ruvai_droid::launch::cache_key(&apk))
        .collect();
    let Ok(rd) = std::fs::read_dir(super::droid::unpack_cache()) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if e.path().is_dir() && !name.starts_with('.') && !keys.contains(&name) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn prune_unpacked(_: &Installed) {}

/// The APKs in a bundle (.xapk, .apkm, .apks, or a zip of APKs), extracted
/// into `into`. A plain APK is returned as is.
fn unbundle(file: &Path, into: &Path) -> Result<Vec<PathBuf>> {
    let names = zip_names(file)?;
    if names.iter().any(|n| n == "AndroidManifest.xml") {
        return Ok(vec![file.to_path_buf()]);
    }
    std::fs::create_dir_all(into)?;
    let mut z = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(file)?))?;
    let mut out = vec![];
    for i in 0..z.len() {
        let mut e = z.by_index(i)?;
        let Some(name) = e.enclosed_name().and_then(|p| p.file_name().map(|n| n.to_owned())) else { continue };
        if e.is_dir() || !name.to_string_lossy().to_ascii_lowercase().ends_with(".apk") {
            continue;
        }
        let to = into.join(&name);
        std::io::copy(&mut e, &mut std::fs::File::create(&to)?).with_context(|| format!("couldn't extract {}", name.to_string_lossy()))?;
        out.push(to);
    }
    if out.is_empty() {
        bail!("{} has no APKs in it (encrypted bundles can't be used)", file.display());
    }
    Ok(out)
}

fn scratch(name: &str) -> PathBuf {
    root().join(format!(".download/{name}"))
}

/// Download `r` and install it.
pub async fn install_remote(r: &Remote, progress: &ProgressFn) -> Result<Installed> {
    let _busy = BUSY.lock().await;
    let result = download_and_install(r, progress).await;
    let mut st = STATUS.lock();
    st.downloading = None;
    st.installing = None;
    if let Err(e) = &result {
        st.error = Some(format!("{e:#}"));
    }
    result
}

async fn download_and_install(r: &Remote, progress: &ProgressFn) -> Result<Installed> {
    use futures::StreamExt;
    use tokio::io::AsyncWriteExt;
    let dir = scratch(&r.version);
    let _ = tokio::fs::remove_dir_all(&dir).await;
    tokio::fs::create_dir_all(&dir).await?;
    let file = dir.join(if r.xapk { "roblox.xapk" } else { "roblox.apk" });
    let res = crate::http::DOWNLOAD.get(&r.url).send().await.context("couldn't start the download")?;
    if !res.status().is_success() {
        bail!("the mirror answered {} for Roblox {}", res.status(), r.version);
    }
    let total = res.content_length().unwrap_or(r.size);
    let mut out = tokio::fs::File::create(&file).await?;
    let mut done = 0u64;
    let mut stream = res.bytes_stream();
    let mut last_report = 0u64;
    STATUS.lock().downloading = Some((r.version.clone(), 0, total));
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.context("the download was interrupted")?;
        out.write_all(&chunk).await?;
        done += chunk.len() as u64;
        if done - last_report >= 1 << 20 || done == total {
            last_report = done;
            STATUS.lock().downloading = Some((r.version.clone(), done, total));
            let mb = |b: u64| b as f64 / (1 << 20) as f64;
            progress(Progress::downloading(&r.version, done as usize, total.max(done) as usize, format!("Downloading Roblox {} · {:.0} / {:.0} MB", r.version, mb(done), mb(total))));
        }
    }
    out.flush().await?;
    drop(out);
    if total > 0 && done != total {
        bail!("the download stopped early ({done} of {total} bytes)");
    }
    {
        let mut st = STATUS.lock();
        st.downloading = None;
        st.installing = Some(r.version.clone());
    }
    progress(Progress::extracting(&r.version, 0, 1, format!("Checking Roblox {}'s signature", r.version)));
    let (version, d) = (r.version.clone(), dir.clone());
    let installed = tokio::task::spawn_blocking(move || -> Result<Installed> {
        let apks = unbundle(&file, &d.join("apks"))?;
        let i = install_set(&apks, "APKPure")?;
        if i.version != version {
            bail!("the mirror's {version} is really {}", i.version);
        }
        Ok(i)
    })
    .await??;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    progress(Progress::ready(&installed.version, &format!("Roblox {} is ready", installed.version)));
    Ok(installed)
}

/// Install Roblox from an APK or bundle the user picked.
pub async fn import(file: PathBuf, progress: &ProgressFn) -> Result<Installed> {
    let _busy = BUSY.lock().await;
    STATUS.lock().installing = Some("from file".into());
    progress(Progress::extracting("", 0, 1, "Checking the APK's signature".into()));
    let result = tokio::task::spawn_blocking(move || -> Result<Installed> {
        let dir = scratch("import");
        let _ = std::fs::remove_dir_all(&dir);
        // Copies, so the user's file stays where it was.
        let apks: Vec<PathBuf> = unbundle(&file, &dir)?
            .into_iter()
            .map(|p| {
                if p.starts_with(&dir) {
                    return Ok(p);
                }
                std::fs::create_dir_all(&dir)?;
                let to = dir.join("base.apk");
                std::fs::copy(&p, &to)?;
                Ok(to)
            })
            .collect::<Result<_>>()?;
        let i = install_set(&apks, "a file");
        let _ = std::fs::remove_dir_all(&dir);
        i
    })
    .await?;
    STATUS.lock().installing = None;
    if let Ok(i) = &result {
        progress(Progress::ready(&i.version, &format!("Roblox {} is ready", i.version)));
    }
    result
}

/// The APKs Sober downloaded, if it ever ran here.
fn sober_download() -> Option<Vec<PathBuf>> {
    let dir = paths::host_home().join(".var/app/org.vinegarhq.Sober/data/sober/packages/x86_64").join(PACKAGE);
    let apks: Vec<PathBuf> = std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "apk")).collect();
    apks.iter().any(|p| p.file_name().is_some_and(|n| n == "base.apk")).then_some(apks)
}

/// Take over Sober's download (copied: Sober's files are left alone).
fn adopt_sober() -> Result<Option<Installed>> {
    let Some(apks) = sober_download() else { return Ok(None) };
    let dir = scratch("sober");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let mut copies = vec![];
    for a in &apks {
        let to = dir.join(a.file_name().unwrap());
        if std::fs::hard_link(a, &to).is_err() {
            std::fs::copy(a, &to)?;
        }
        copies.push(to);
    }
    let i = install_set(&copies, "Sober's download");
    let _ = std::fs::remove_dir_all(&dir);
    i.map(Some)
}

/// Roblox for a launch: what's installed, or (first run) Sober's old
/// download or the mirror's latest, fetched now. Never waits on an update.
pub async fn ensure(progress: &ProgressFn) -> Result<Installed> {
    if let Some(i) = installed() {
        return Ok(i);
    }
    {
        let _busy = BUSY.lock().await;
        if let Some(i) = installed() {
            return Ok(i);
        }
        progress(Progress::checking());
        match tokio::task::spawn_blocking(adopt_sober).await? {
            Ok(Some(i)) => return Ok(i),
            Ok(None) => {}
            Err(e) => tracing::warn!("couldn't take over Sober's Roblox download: {e:#}"),
        }
    }
    let r = latest().await?;
    install_remote(&r, progress).await
}

/// Check the mirror; install its version if it's newer than ours (and not
/// one the user rolled back from). Returns the new install, if any.
pub async fn check_and_update(progress: &ProgressFn) -> Result<Option<Installed>> {
    STATUS.lock().checking = true;
    let (r, play) = tokio::join!(latest(), play_version());
    {
        let mut st = STATUS.lock();
        st.checking = false;
        st.last_check = Some(chrono::Utc::now().timestamp_millis());
        match play {
            Ok(v) => st.play = Some(v),
            // Only a hint: updates don't depend on it.
            Err(e) => tracing::warn!("couldn't read Google Play's Roblox version: {e:#}"),
        }
        match &r {
            Ok(r) => {
                st.latest = Some(r.version.clone());
                st.error = None;
            }
            Err(e) => st.error = Some(format!("{e:#}")),
        }
    }
    let r = r?;
    let current = installed();
    let newer = current.as_ref().is_none_or(|c| compare(&r.version, &c.version) == Ordering::Greater);
    let skipped = current.as_ref().and_then(|c| c.skip_through.as_deref()).is_some_and(|s| compare(&r.version, s) != Ordering::Greater);
    if !newer || skipped {
        return Ok(None);
    }
    install_remote(&r, progress).await.map(Some)
}

/// Go back to the previous version, and skip updates up to the one left.
pub fn rollback() -> Result<Installed> {
    let cur = installed().context("Roblox isn't installed")?;
    let prev = cur.previous.clone().context("there's no previous version to go back to")?;
    let dir = root().join(&prev);
    let apk = dir.join("base.apk");
    if !apk.is_file() {
        bail!("Roblox {prev} isn't on disk any more");
    }
    let info = ruvai_droid::manifest::read(&apk).map_err(anyhow::Error::msg)?;
    if info.version_name != prev {
        bail!("Roblox {prev}'s files say they're {}", info.version_name);
    }
    let source = std::fs::read_to_string(dir.join("source")).unwrap_or_else(|_| "an earlier install".into());
    let new = Installed {
        version: prev,
        code: info.version_code,
        source,
        installed_at: chrono::Utc::now().timestamp_millis(),
        previous: Some(cur.version.clone()),
        skip_through: Some(cur.version.clone()),
    };
    crate::store::write_json_atomic(&current_file(), &new)?;
    after_install(&new);
    Ok(new)
}

/// Clear a rollback's hold, so updates install again.
pub fn resume_updates() -> Result<()> {
    if let Some(mut i) = installed() {
        if i.skip_through.take().is_some() {
            crate::store::write_json_atomic(&current_file(), &i)?;
        }
    }
    Ok(())
}

/// Check now and every few hours while Ruvai runs, if updates are on. Both the
/// Android and the Mac version are kept up to date once they're installed; the
/// one in use is also installed if it's missing. Idempotent.
pub fn start_auto_update() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        // Leftovers of an interrupted download.
        let _ = std::fs::remove_dir_all(root().join(".download"));
        tokio::spawn(async {
            loop {
                let first_install = installed().is_none();
                if settings::settings().auto_update && (!first_install || super::EngineKind::current() == super::EngineKind::Droid) {
                    let r = if first_install { ensure(&super::no_progress()).await.map(Some) } else { check_and_update(&super::no_progress()).await };
                    match r {
                        Ok(Some(i)) => tracing::info!("Roblox {} installed from {}", i.version, i.source),
                        Ok(None) => {}
                        Err(e) => tracing::warn!("Roblox update check failed: {e:#}"),
                    }
                }
                tokio::time::sleep(RECHECK).await;
            }
        });
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        tokio::spawn(async {
            use super::player::{self, Os};
            loop {
                // An open game is using these files: look again soon.
                if !crate::instances::list().is_empty() {
                    tokio::time::sleep(std::time::Duration::from_secs(600)).await;
                    continue;
                }
                let wanted = player::installed_version(Os::Mac).is_some() || super::EngineKind::current() == super::EngineKind::MacOnLinux;
                if settings::settings().auto_update && wanted {
                    match player::ensure_installed(Os::Mac, &super::no_progress(), false).await {
                        Ok(v) => tracing::info!("Roblox for Mac is at {v}"),
                        Err(e) => tracing::warn!("Roblox for Mac update check failed: {e:#}"),
                    }
                }
                tokio::time::sleep(RECHECK).await;
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically() {
        assert_eq!(compare("2.750.2046", "2.749.1427"), Ordering::Greater);
        assert_eq!(compare("2.749.1427", "2.749.1427"), Ordering::Equal);
        assert_eq!(compare("2.749.999", "2.749.1427"), Ordering::Less);
        assert_eq!(compare("2.750", "2.750.0"), Ordering::Equal);
    }

    #[test]
    fn reads_play_version_not_reviews() {
        let html = r#"x"]]],"2.741.1061",null,null,null,[1,0],null,1],null,[[["2.750.2046"]],[[[36]],[[[26,"8.0"]]]]],null"#;
        assert_eq!(parse_play(html).as_deref(), Some("2.750.2046"));
        assert_eq!(parse_play(r#"x"]]],"2.741.1061",null"#), None);
    }

    #[test]
    fn play_only_versions() {
        let inst = |v: &str, skip: Option<&str>| Installed { version: v.into(), code: 1, source: String::new(), installed_at: 0, previous: None, skip_through: skip.map(Into::into) };
        let st = |play: &str, mirror: Option<&str>| UpdateStatus { play: Some(play.into()), latest: mirror.map(Into::into), ..Default::default() };
        let old = inst("2.750.1", None);
        assert_eq!(st("2.751.1", Some("2.749.1")).only_on_play(Some(&old)), Some("2.751.1"));
        assert_eq!(st("2.751.1", None).only_on_play(None), Some("2.751.1"));
        // Installed already, on the mirror already, or rolled back from.
        assert_eq!(st("2.750.1", Some("2.749.1")).only_on_play(Some(&old)), None);
        assert_eq!(st("2.751.1", Some("2.751.1")).only_on_play(Some(&old)), None);
        assert_eq!(st("2.751.1", None).only_on_play(Some(&inst("2.750.1", Some("2.751.1")))), None);
        assert_eq!(UpdateStatus::default().only_on_play(Some(&old)), None);
    }

    /// `RUVAI_LIVE_PLAY=1` reads the real page.
    #[tokio::test]
    async fn live_play_version() {
        if std::env::var_os("RUVAI_LIVE_PLAY").is_some() {
            eprintln!("Play: {}, mirror: {}", play_version().await.unwrap(), latest().await.unwrap().version);
        }
    }

    #[test]
    fn reads_apkpure_listing() {
        use base64::Engine;
        let meta = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode("dev=Roblox%20Corporation&t=apk&s=242401381&vn=2.749.1427&vc=24086");
        let url = |v: &str| format!("https://download.pureapk.com/b/APK/abc?_fn=x&c=2%7CGAME%7C{meta}&v={v}");
        let mut body = vec![0x0a, 0x10];
        for (v, kind) in [("2.749.1427", "APKJ"), ("2.748.1527", "XAPKJ")] {
            body.extend_from_slice(format!("\x12{v}:({ROBLOX_CERT_SHA1}A333\x00\x01junk").as_bytes());
            body.extend_from_slice(format!("{kind}\x08\x02{}\x00more", url(v)).as_bytes());
        }
        // Signed by someone else: ignored.
        body.extend_from_slice(format!("\x12{}:({}APKJ\x01\x02{}", "9.9.9", "0".repeat(40), url("9.9.9")).as_bytes());
        let r = parse_apkpure(&body);
        assert_eq!(r.len(), 2, "{r:?}");
        assert_eq!(r[0].version, "2.749.1427");
        assert!(!r[0].xapk && r[1].xapk);
        assert_eq!(r[0].size, 242401381);
        assert!(r[1].url.ends_with("v=2.748.1527"));
    }
}

#[cfg(test)]
mod live_tests {
    /// `RUVAI_TEST_APKPURE=<saved response>` parses a real listing.
    #[test]
    fn reads_a_saved_listing() {
        let Some(p) = std::env::var_os("RUVAI_TEST_APKPURE") else { return };
        let r = super::parse_apkpure(&std::fs::read(p).unwrap());
        for x in &r {
            eprintln!("{} {} {} {}", x.version, x.size, x.xapk, &x.url[..60]);
        }
        assert!(r.len() > 5);
    }
}

#[cfg(test)]
mod live_update_tests {
    use super::*;

    /// `RUVAI_LIVE_UPDATE=<scratch folder>` runs the whole flow against the
    /// real mirror in that folder: first run, update check, download,
    /// install from file, roll back. `RUVAI_TEST_APK` is the file to import.
    #[tokio::test(flavor = "multi_thread")]
    async fn whole_flow() {
        let Some(dir) = std::env::var_os("RUVAI_LIVE_UPDATE") else { return };
        crate::paths::set_root(PathBuf::from(dir));
        let p = super::super::no_progress();
        let first = ensure(&p).await.unwrap();
        eprintln!("first run: {} from {}", first.version, first.source);
        let upd = check_and_update(&p).await.unwrap();
        eprintln!("check: {:?} (mirror newest {:?})", upd.as_ref().map(|i| &i.version), status().latest);
        let r = latest().await.unwrap();
        let fresh = install_remote(&r, &p).await.unwrap();
        eprintln!("downloaded: {} from {} (previous {:?})", fresh.version, fresh.source, fresh.previous);
        assert_eq!(fresh.version, r.version);
        assert!(fresh.apk().is_file());
        if let Some(f) = std::env::var_os("RUVAI_TEST_APK") {
            let i = import(PathBuf::from(f), &p).await.unwrap();
            eprintln!("imported: {} (previous {:?})", i.version, i.previous);
        }
        let back = rollback().unwrap();
        eprintln!("rolled back to {} (skipping through {:?})", back.version, back.skip_through);
        assert!(back.apk().is_file());
        let after = check_and_update(&p).await.unwrap();
        eprintln!("check after rollback: {:?}", after.map(|i| i.version));
        resume_updates().unwrap();
        let dirs: Vec<_> = std::fs::read_dir(root()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        eprintln!("on disk: {dirs:?}");
    }
}

#[cfg(test)]
mod live_mod_tests {
    use super::*;

    /// `RUVAI_MOD_UPDATE=<data folder>` (holding settings.json and the mods
    /// it names) with `RUVAI_OLD_APKS` and `RUVAI_NEW_APKS` (colon-separated
    /// APK sets): install the old version, update to the new one, and show
    /// how the mods fit each.
    #[test]
    fn mods_after_update() {
        let Some(dir) = std::env::var_os("RUVAI_MOD_UPDATE") else { return };
        crate::paths::set_root(PathBuf::from(dir));
        // install_set moves its files: hand it copies.
        let set = |var: &str| {
            let tmp = scratch(var);
            std::fs::create_dir_all(&tmp).unwrap();
            std::env::split_paths(&std::env::var_os(var).unwrap())
                .map(|p| {
                    let to = tmp.join(p.file_name().unwrap());
                    std::fs::copy(&p, &to).unwrap();
                    to
                })
                .collect::<Vec<_>>()
        };
        let old = install_set(&set("RUVAI_OLD_APKS"), "test").unwrap();
        let r = mod_report().unwrap().unwrap();
        eprintln!("{}: {} replaced, unmatched {:?}", old.version, r.check.replaced, r.check.unmatched);
        let new = install_set(&set("RUVAI_NEW_APKS"), "test").unwrap();
        assert_eq!(new.previous.as_deref(), Some(old.version.as_str()));
        let r = status().mods.unwrap();
        eprintln!("{} (after update): {} replaced, unmatched {:?}, lost {:?}", r.version, r.check.replaced, r.check.unmatched, r.lost);
        assert_eq!(r.version, new.version);
        // Overlay for a launch: every mod file lands where the runtime reads it.
        let home = PathBuf::from(std::env::var_os("RUVAI_MOD_UPDATE").unwrap()).join("home");
        super::super::droid::apply_mods(&home, &new.apk(), &new.version).unwrap();
        let ov = super::super::droid::overlay(&home);
        let written: Vec<String> = serde_json::from_slice(&std::fs::read(ov.join(".ruvai-overlay.json")).unwrap()).unwrap();
        eprintln!("overlay: {} files", written.len());
        // A user mod for a file only the old version has: the update must
        // name it as lost.
        if let Some(rel) = std::env::var_os("RUVAI_GONE_ASSET") {
            let rel = rel.to_string_lossy().into_owned();
            let f = paths::mods().join(&rel);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, b"mod").unwrap();
            let r = mod_report().unwrap().unwrap();
            eprintln!("with a mod for {rel}: lost {:?}, stray {:?}", r.lost, r.stray);
            assert_eq!(r.lost, vec![rel]);
            let _ = std::fs::remove_file(f);
        }
        assert!(written.iter().all(|rel| ov.join(rel).is_file()));
    }
}
