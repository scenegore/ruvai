//! ReShade presets and the shader packs they use, for the ruvai-fx layer.
//! Packs are kept as their authors publish them; Ruvai carries none itself.

use super::fx::dir;
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

/// What's worth keeping of a pack.
const KEEP: [&str; 7] = ["fx", "fxh", "png", "jpg", "jpeg", "bmp", "tga"];
/// More than any real pack unpacks to.
const MOST: u64 = 1 << 30;

/// The packs most presets are made with, at the versions tried with Ruvai.
pub const COMMON: [(&str, &str); 8] = [
    ("ReShade", "crosire/reshade-shaders/archive/fd0022170615ce0d8162d219bff07232fa6dd84f"),
    ("SweetFX", "CeeJayDK/SweetFX/archive/93ddf39b357f5da534ed6d34ba4ec8cc7dcfa361"),
    ("qUINT", "martymcmodding/qUINT/archive/98fed77b26669202027f575a6d8f590426c21ebd"),
    ("prod80", "prod80/prod80-ReShade-Repository/archive/1c2ed5b093b03c558bfa6aea45c2087052e99554"),
    ("OtisFX", "FransBouma/OtisFX/archive/193aa0bf07ee82fbd5f142b5b813b19c5d169745"),
    ("Fubax", "Fubaxiusz/fubax-shaders/archive/d902cc2e8216f10801019b02b09f7bd55449fd79"),
    ("AstrayFX", "BlueSkyDefender/AstrayFX/archive/59bae8b33e34f37a8e521e666864085ccbf08535"),
    ("FXShaders", "luluco250/FXShaders/archive/76365e35c48e30170985ca371e67d8daf8eb9a98"),
];

/// Ours, made with the packs above; put there with them.
const STARTERS: [(&str, &str); 3] = [
    ("Ruvai Light", include_str!("../../assets/reshade/Ruvai Light.ini")),
    ("Ruvai Soft", include_str!("../../assets/reshade/Ruvai Soft.ini")),
    ("Ruvai Reflections", include_str!("../../assets/reshade/Ruvai Reflections.ini")),
];

pub fn packs_dir() -> PathBuf {
    dir().join("Packs")
}

fn presets_dir() -> PathBuf {
    dir().join("Presets")
}

/// A name that's safe as a file's, and nothing else.
fn tidy(name: &str) -> String {
    let t: String = name.chars().map(|c| if c.is_alphanumeric() || " -_().".contains(c) { c } else { '_' }).collect();
    t.trim_matches(['.', ' ']).chars().take(80).collect()
}

/// Where a preset chosen in the settings is; None if it's gone.
pub fn preset(name: &str) -> Option<PathBuf> {
    if name.is_empty() || tidy(name) != name {
        return None;
    }
    Some(presets_dir().join(format!("{name}.ini"))).filter(|p| p.is_file())
}

fn names(dir: &Path, of: impl Fn(&Path) -> Option<String>) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| of(&e.path())).collect();
    v.sort_by_key(|n| n.to_lowercase());
    v
}

pub fn presets() -> Vec<String> {
    names(&presets_dir(), |p| p.extension().is_some_and(|x| x == "ini").then(|| Some(p.file_stem()?.to_str()?.to_owned()))?)
}

pub fn packs() -> Vec<String> {
    names(&packs_dir(), |p| p.is_dir().then(|| Some(p.file_name()?.to_str()?.to_owned()))?.filter(|n| !n.ends_with(".part")))
}

/// The shader files a preset runs: `Techniques=Name@File.fx,…`
fn wanted(text: &str) -> Option<Vec<String>> {
    let line = text.lines().take_while(|l| !l.trim_start().starts_with('[')).find_map(|l| l.trim_start_matches('\u{feff}').trim().strip_prefix("Techniques="))?;
    let mut v: Vec<String> = vec![];
    for t in line.split(',').filter(|t| !t.trim().is_empty()) {
        let f = t.trim().split_once('@').map_or(String::new(), |(_, f)| f.to_owned());
        if !v.contains(&f) {
            v.push(f);
        }
    }
    Some(v)
}

/// Keep a copy of a preset. Returns its name.
pub fn import_preset(file: &Path) -> Result<String> {
    let bytes = std::fs::read(file)?;
    if wanted(&String::from_utf8_lossy(&bytes)).is_none_or(|w| w.is_empty()) {
        bail!("that file isn't a ReShade preset: it doesn't say which effects to run");
    }
    let name = tidy(&file.file_stem().context("no file name")?.to_string_lossy());
    if name.is_empty() {
        bail!("that file has no usable name");
    }
    std::fs::create_dir_all(presets_dir())?;
    std::fs::write(presets_dir().join(format!("{name}.ini")), bytes)?;
    Ok(name)
}

pub fn remove_preset(name: &str) -> Result<()> {
    std::fs::remove_file(preset(name).context("that preset is already gone")?)?;
    Ok(())
}

/// Shader files a preset needs that no pack here has.
pub fn missing(name: &str) -> Vec<String> {
    let Some(text) = preset(name).and_then(|p| std::fs::read(p).ok()) else { return vec![] };
    let have: std::collections::HashSet<String> =
        super::mods::walk(&packs_dir()).iter().filter_map(|p| Some(p.file_name()?.to_str()?.to_lowercase())).collect();
    wanted(&String::from_utf8_lossy(&text)).unwrap_or_default().into_iter().filter(|f| !f.is_empty() && !have.contains(&f.to_lowercase())).collect()
}

fn keep(p: &Path) -> bool {
    p.extension().and_then(|x| x.to_str()).is_some_and(|x| KEEP.contains(&&*x.to_ascii_lowercase()))
}

/// Put a pack in place whole, over an older one of the same name.
fn install(name: &str, fill: impl FnOnce(&Path) -> Result<usize>) -> Result<usize> {
    let name = tidy(name);
    if name.is_empty() {
        bail!("that pack has no usable name");
    }
    let (dest, part) = (packs_dir().join(&name), packs_dir().join(format!("{name}.part")));
    let _ = std::fs::remove_dir_all(&part);
    std::fs::create_dir_all(&part)?;
    let done = fill(&part).and_then(|n| {
        if n == 0 {
            bail!("there are no ReShade shaders (.fx files) in it");
        }
        if dest.exists() {
            std::fs::remove_dir_all(&dest)?;
        }
        std::fs::rename(&part, &dest)?;
        Ok(n)
    });
    if done.is_err() {
        let _ = std::fs::remove_dir_all(&part);
    }
    done
}

fn unzip(from: impl std::io::Read + std::io::Seek, to: &Path) -> Result<usize> {
    let mut z = zip::ZipArchive::new(from)?;
    let (mut shaders, mut left) = (0, MOST);
    for i in 0..z.len() {
        let mut e = z.by_index(i)?;
        let Some(rel) = e.enclosed_name().filter(|n| !e.is_dir() && keep(n)) else { continue };
        let out = to.join(&rel);
        std::fs::create_dir_all(out.parent().unwrap())?;
        let n = std::io::copy(&mut std::io::Read::take(&mut e, left + 1), &mut std::fs::File::create(&out)?)?;
        left = left.checked_sub(n).context("that pack is too big")?;
        shaders += usize::from(rel.extension().is_some_and(|x| x.eq_ignore_ascii_case("fx")));
    }
    Ok(shaders)
}

/// Add a pack from a .zip or a folder. Returns how many shaders it has.
pub fn import_pack(from: &Path) -> Result<usize> {
    let name = if from.is_dir() { from.file_name() } else { from.file_stem() }.context("no file name")?.to_string_lossy().into_owned();
    if from.is_file() {
        return install(&name, |to| unzip(std::io::BufReader::new(std::fs::File::open(from)?), to));
    }
    let files: Vec<PathBuf> = super::mods::walk(from).into_iter().filter(|f| keep(f)).collect();
    if packs_dir().starts_with(from) || from.starts_with(packs_dir()) {
        bail!("pick the folder with the pack in it");
    }
    install(&name, |to| {
        let mut shaders = 0;
        for f in &files {
            let out = to.join(f.strip_prefix(from)?);
            std::fs::create_dir_all(out.parent().unwrap())?;
            std::fs::copy(f, &out)?;
            shaders += usize::from(f.extension().is_some_and(|x| x.eq_ignore_ascii_case("fx")));
        }
        Ok(shaders)
    })
}

pub fn has_common() -> bool {
    COMMON.iter().all(|(n, _)| packs_dir().join(n).is_dir())
}

/// Get the usual packs from their authors' own pages. Returns how many
/// shaders came with them.
pub async fn download_common() -> Result<usize> {
    let mut total = 0;
    for (name, at) in COMMON {
        if packs_dir().join(name).is_dir() {
            continue;
        }
        let url = format!("https://github.com/{at}.zip");
        let bytes = crate::http::DOWNLOAD.get(url).send().await?.error_for_status()?.bytes().await.with_context(|| format!("couldn't download {name}"))?;
        total += tokio::task::spawn_blocking(move || install(name, |to| unzip(std::io::Cursor::new(bytes), to))).await?.with_context(|| format!("couldn't unpack {name}"))?;
    }
    std::fs::create_dir_all(presets_dir())?;
    for (name, text) in STARTERS {
        let file = presets_dir().join(format!("{name}.ini"));
        if !file.exists() {
            std::fs::write(file, text)?;
        }
    }
    Ok(total)
}

/// How the last preset went in the game: what ran, and what didn't and why.
#[derive(serde::Deserialize, Default, Clone)]
#[serde(default)]
pub struct Report {
    pub preset: PathBuf,
    pub running: Vec<String>,
    pub failed: Vec<(String, String)>,
}

pub fn report(name: &str) -> Option<Report> {
    let r: Report = serde_json::from_slice(&std::fs::read(dir().join("reshade.json")).ok()?).ok()?;
    (Some(&r.preset) == preset(name).as_ref()).then_some(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_preset_needs() {
        let t = "PreprocessorDefinitions=\nTechniques=A@One.fx,B@one2.fx, C@One.fx,Old\n[One.fx]\nTechniques=x@no.fx\n";
        assert_eq!(wanted(t).unwrap(), ["One.fx", "one2.fx", ""]);
        assert!(wanted("[a]\nTechniques=x@y.fx").is_none());
        assert_eq!(tidy("../My: Preset"), "_My_ Preset");
        assert!(preset("../settings").is_none());
    }

    #[test]
    fn only_shaders_and_pictures_come_out_of_a_zip() {
        use std::io::Write;
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        for f in ["p/Shaders/A.fx", "p/Shaders/A.fxh", "p/Textures/a.PNG", "p/setup.exe", "../../out.fx"] {
            z.start_file(f, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b"x").unwrap();
        }
        let dir = std::env::temp_dir().join(format!("ruvai-pack-{}", std::process::id()));
        assert_eq!(unzip(z.finish().unwrap(), &dir).unwrap(), 1);
        assert_eq!(super::super::mods::walk(&dir).len(), 3);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Needs the internet. Run with RUVAI_HOME set to a folder to fill:
    /// `cargo test -p ruvai-core common_packs -- --ignored`
    #[tokio::test]
    #[ignore]
    async fn common_packs_cover_the_starters() {
        assert!(std::env::var_os("RUVAI_HOME").is_some(), "set RUVAI_HOME first");
        let _ = download_common().await.unwrap();
        assert!(has_common());
        for (name, _) in STARTERS {
            assert_eq!(missing(name), Vec::<String>::new(), "{name}");
        }
    }
}
