//! The official Roblox player on Windows and macOS: download, install into
//! Ruvai's own Versions folder, apply FastFlags and mods, launch.
//! Package layout and CDN fallback order follow Bloxstrap/Voidstrap (MIT).

use super::{Progress, ProgressFn, mods};
use crate::{http, paths, settings};
use anyhow::{Context, Result, anyhow, bail};
use futures::StreamExt;
use md5::{Digest, Md5};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

const CDN_HOSTS: [&str; 3] = ["https://setup.rbxcdn.com", "https://setup-aws.rbxcdn.com", "https://setup-ak.rbxcdn.com"];

fn package_dir(name: &str) -> &'static str {
    match name {
        "shaders.zip" => "shaders/",
        "ssl.zip" => "ssl/",
        "WebView2RuntimeInstaller.zip" => "WebView2RuntimeInstaller/",
        "content-avatar.zip" => "content/avatar/",
        "content-configs.zip" => "content/configs/",
        "content-fonts.zip" => "content/fonts/",
        "content-sky.zip" => "content/sky/",
        "content-sounds.zip" => "content/sounds/",
        "content-textures2.zip" => "content/textures/",
        "content-models.zip" => "content/models/",
        "content-textures3.zip" => "PlatformContent/pc/textures/",
        "content-terrain.zip" => "PlatformContent/pc/terrain/",
        "content-platform-fonts.zip" => "PlatformContent/pc/fonts/",
        "content-platform-dictionaries.zip" => "PlatformContent/pc/shared_compression_dictionaries/",
        "extracontent-luapackages.zip" => "ExtraContent/LuaPackages/",
        "extracontent-translations.zip" => "ExtraContent/translations/",
        "extracontent-models.zip" => "ExtraContent/models/",
        "extracontent-textures.zip" => "ExtraContent/textures/",
        "extracontent-places.zip" => "ExtraContent/places/",
        _ => "",
    }
}

const APP_SETTINGS_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<Settings>\r\n\t<ContentFolder>content</ContentFolder>\r\n\t<BaseUrl>http://www.roblox.com</BaseUrl>\r\n</Settings>\r\n";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Os {
    Windows,
    Mac,
}

impl Os {
    fn binary_type(self) -> &'static str {
        match self {
            Os::Windows => "WindowsPlayer",
            Os::Mac => "MacPlayer",
        }
    }
}

pub async fn latest_version(os: Os, channel: &str) -> Result<String> {
    let live = channel.is_empty() || channel.eq_ignore_ascii_case("live");
    let path = if live {
        format!("/v2/client-version/{}", os.binary_type())
    } else {
        format!("/v2/client-version/{}/channel/{}", os.binary_type(), http::enc(channel))
    };
    let v: serde_json::Value = http::get(&format!("https://clientsettingscdn.roblox.com{path}"), None)
        .await
        .context("Couldn't check the latest Roblox version")?;
    v["clientVersionUpload"].as_str().map(str::to_string).ok_or_else(|| anyhow!("Roblox did not return a version."))
}

pub fn version_dir(v: &str) -> PathBuf {
    paths::versions().join(v)
}

pub fn executable(os: Os, v: &str) -> PathBuf {
    match os {
        Os::Mac => version_dir(v).join("RobloxPlayer.app/Contents/MacOS/RobloxPlayer"),
        Os::Windows => version_dir(v).join("RobloxPlayerBeta.exe"),
    }
}

fn client_settings_dir(os: Os, v: &str) -> PathBuf {
    match os {
        Os::Mac => version_dir(v).join("RobloxPlayer.app/Contents/MacOS/ClientSettings"),
        Os::Windows => version_dir(v).join("ClientSettings"),
    }
}

pub fn content_root(os: Os, v: &str) -> PathBuf {
    match os {
        Os::Mac => version_dir(v).join("RobloxPlayer.app/Contents/Resources"),
        Os::Windows => version_dir(v),
    }
}

fn resource_urls(resource: &str) -> Vec<String> {
    CDN_HOSTS
        .iter()
        .map(|h| format!("{h}/channel/common{resource}"))
        .chain(CDN_HOSTS.iter().map(|h| format!("{h}{resource}")))
        .collect()
}

async fn fetch_first(urls: &[String]) -> Result<Vec<u8>> {
    let mut last = anyhow!("Download failed.");
    for u in urls {
        match http::DOWNLOAD.get(u).send().await {
            Ok(r) if r.status().is_success() => return Ok(r.bytes().await?.to_vec()),
            Ok(r) => last = anyhow!("{} for {u}", r.status()),
            Err(e) => last = e.into(),
        }
    }
    Err(last)
}

fn parse_manifest(text: &str) -> Result<Vec<(String, String)>> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    if lines.first() != Some(&"v0") {
        bail!("Unknown Roblox package manifest format.");
    }
    Ok(lines[1..]
        .chunks(4)
        .filter_map(|c| {
            let (name, md5) = (*c.first()?, *c.get(1)?);
            name.ends_with(".zip").then(|| (name.to_string(), md5.to_ascii_lowercase()))
        })
        .collect())
}

fn extract_zip(data: &[u8], dest: &Path) -> Result<()> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(data))?;
    for i in 0..z.len() {
        let mut f = z.by_index(i)?;
        let Some(rel) = f.enclosed_name() else { continue };
        // Roblox zips use backslashes on Windows packages.
        let rel = PathBuf::from(rel.to_string_lossy().replace('\\', "/"));
        let out = dest.join(rel);
        if f.is_dir() {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(d) = out.parent() {
            std::fs::create_dir_all(d)?;
        }
        let mut w = std::fs::File::create(&out)?;
        std::io::copy(&mut f, &mut w)?;
    }
    Ok(())
}

async fn install_windows(version: &str, progress: &ProgressFn) -> Result<()> {
    let manifest = fetch_first(&resource_urls(&format!("/{version}-rbxPkgManifest.txt"))).await?;
    let packages = parse_manifest(&String::from_utf8_lossy(&manifest))?;
    let target = version_dir(version);
    std::fs::create_dir_all(&target)?;
    let total = packages.len();
    let done = AtomicUsize::new(0);
    progress(Progress::downloading(version, 0, total, format!("Downloading {total} packages")));
    let results: Vec<Result<()>> = futures::stream::iter(packages.into_iter().map(|(name, md5)| {
        let target = target.clone();
        let done = &done;
        async move {
            let data = fetch_first(&resource_urls(&format!("/{version}-{name}"))).await?;
            let got = hex(&Md5::digest(&data));
            if got != md5 {
                bail!("{name} failed its checksum. Try again.");
            }
            let dest = target.join(package_dir(&name));
            tokio::task::spawn_blocking(move || extract_zip(&data, &dest)).await??;
            let n = done.fetch_add(1, Ordering::SeqCst) + 1;
            progress(Progress::extracting(version, n, total, name));
            Ok(())
        }
    }))
    .buffer_unordered(4)
    .collect()
    .await;
    results.into_iter().collect::<Result<Vec<_>>>()?;
    std::fs::write(target.join("AppSettings.xml"), APP_SETTINGS_XML)?;
    Ok(())
}

async fn install_mac(version: &str, progress: &ProgressFn) -> Result<()> {
    install_mac_app(version, "RobloxPlayer.zip", "RobloxPlayer.app", progress).await
}

/// Download one of Roblox's Mac apps and unpack it into its version folder.
pub(super) async fn install_mac_app(version: &str, package: &str, app: &str, progress: &ProgressFn) -> Result<()> {
    let arch = if cfg!(target_arch = "aarch64") { "mac/arm64/" } else { "mac/" };
    progress(Progress::downloading(version, 0, 1, format!("Downloading {app}")));
    let data = fetch_first(&resource_urls(&format!("/{arch}{version}-{package}"))).await?;
    let target = version_dir(version);
    std::fs::create_dir_all(&target)?;
    let zip_path = paths::downloads().join(format!("{version}-{package}"));
    std::fs::write(&zip_path, data)?;
    progress(Progress::extracting(version, 0, 1, format!("Extracting {app}")));
    let unpacked = unpack_mac(&zip_path, &target).await;
    let _ = std::fs::remove_file(&zip_path);
    unpacked.with_context(|| format!("Extracting {app} failed."))
}

/// ditto keeps symlinks, permissions and the code signature intact.
#[cfg(target_os = "macos")]
async fn unpack_mac(zip: &Path, target: &Path) -> Result<()> {
    let st = tokio::process::Command::new("ditto").arg("-xk").arg(zip).arg(target).status().await?;
    if st.success() { Ok(()) } else { Err(anyhow!("ditto: {st}")) }
}

/// The zip crate restores symlinks and permissions, and refuses entries that
/// would land outside the folder.
#[cfg(not(target_os = "macos"))]
async fn unpack_mac(zip: &Path, target: &Path) -> Result<()> {
    let (zip, target) = (zip.to_path_buf(), target.to_path_buf());
    tokio::task::spawn_blocking(move || {
        zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(&zip)?))?.extract(&target)?;
        Ok(())
    })
    .await?
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn installed_version(os: Os) -> Option<String> {
    settings::state().installed_version.filter(|v| executable(os, v).exists())
}

static INSTALL_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Make sure a usable version is installed (updating if allowed) and that
/// FastFlags and mods are applied. Returns the version.
pub async fn ensure_installed(os: Os, progress: &ProgressFn, force_latest: bool) -> Result<String> {
    let _guard = INSTALL_LOCK.lock().await;
    let s = settings::settings();
    let current = installed_version(os);
    if let Some(cur) = &current {
        if !s.auto_update && !force_latest {
            apply_customizations(os, cur)?;
            return Ok(cur.clone());
        }
    }
    progress(Progress::checking());
    let version = match latest_version(os, &s.channel).await {
        Ok(v) => v,
        Err(e) => {
            if let Some(cur) = current {
                apply_customizations(os, &cur)?;
                progress(Progress::ready(&cur, "Using installed Roblox (update check failed)"));
                return Ok(cur);
            }
            return Err(e);
        }
    };
    if !executable(os, &version).exists() {
        let _ = std::fs::remove_dir_all(version_dir(&version));
        let r = match os {
            Os::Windows => install_windows(&version, progress).await,
            Os::Mac => install_mac(&version, progress).await,
        };
        if let Err(e) = r.and_then(|_| {
            if executable(os, &version).exists() { Ok(()) } else { Err(anyhow!("Install finished but the player is missing.")) }
        }) {
            let _ = std::fs::remove_dir_all(version_dir(&version));
            progress(Progress::error(&e.to_string()));
            return Err(e);
        }
    }
    if s.mod_generator.enabled && super::modgen::cached(&version, &s.mod_generator).is_none() {
        progress(Progress::extracting(&version, 0, 0, "Recolouring UI icons".into()));
        let root = content_root(os, &version);
        let (v, prefs) = (version.clone(), s.mod_generator.clone());
        let _ = tokio::task::spawn_blocking(move || super::modgen::generate_from_dir(&root, &v, &prefs)).await;
    }
    apply_customizations(os, &version)?;
    settings::STATE.update(|st| {
        st.installed_version = Some(version.clone());
        st.installed_channel = Some(s.channel.clone());
    });
    remove_old_versions(&version);
    progress(Progress::ready(&version, "Roblox is up to date"));
    Ok(version)
}

/// Write FastFlags (with the FPS cap) and apply mods.
pub fn apply_customizations(os: Os, version: &str) -> Result<()> {
    let s = settings::settings();
    let dir = client_settings_dir(os, version);
    std::fs::create_dir_all(&dir)?;
    let flags = if cfg!(target_os = "linux") { settings::mac_flags(&s) } else { settings::effective_flags(&s) };
    std::fs::write(dir.join("ClientAppSettings.json"), serde_json::to_vec_pretty(&flags)?)?;
    let root = content_root(os, version);
    let generated = if s.mod_generator.enabled { super::modgen::cached(version, &s.mod_generator) } else { None };
    let set = mods::collect(&s, generated.as_deref(), mods::FontSource::Dir(&root));
    mods::apply_to_install(&root, &set)?;
    Ok(())
}

fn roblox_running() -> bool {
    // On Linux the Mac player runs inside Ruvai's runtime program.
    if cfg!(target_os = "linux") {
        return super::process_running("ruvai-mac") || super::process_running("RobloxPlayer");
    }
    super::process_running(if cfg!(windows) { "RobloxPlayerBeta.exe" } else { "RobloxPlayer" })
}

/// Delete superseded versions, but never while a Roblox client may use one.
fn remove_old_versions(keep: &str) {
    if roblox_running() {
        return;
    }
    if let Ok(rd) = std::fs::read_dir(paths::versions()) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            // Studio's versions are looked after separately.
            if n != keep && n.starts_with("version-") && !e.path().join("RobloxStudio.app").exists() {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
}

/// Where the player writes its logs.
pub fn log_dir(os: Os) -> PathBuf {
    match os {
        Os::Mac => paths::home().join("Library/Logs/Roblox"),
        Os::Windows => std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| paths::home().join("AppData/Local"))
            .join("Roblox/logs"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn manifest() {
        let m = "v0\nRobloxApp.zip\nABC\n1\n2\nshaders.zip\ndef\n3\n4\n";
        let p = super::parse_manifest(m).unwrap();
        assert_eq!(p, vec![("RobloxApp.zip".into(), "abc".into()), ("shaders.zip".into(), "def".into())]);
    }
}
