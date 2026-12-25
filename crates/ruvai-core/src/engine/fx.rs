//! Picture effects ("shaders") in the Linux runtimes. Ruvai's own Vulkan
//! layer (ruvai-fx, kept in its own repository) draws them over the finished
//! picture; this tells the Vulkan loader about it and hands it the settings,
//! which it follows while the game runs.

use crate::paths;
use crate::settings::FxPrefs;
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

const LAYER: &str = "VK_LAYER_RUVAI_effects";
const LIBRARY: &str = "libruvai_fx.so";

/// The layer's library: beside Ruvai, or in `lib` next to its `bin`.
pub fn library() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("RUVAI_FX").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.join(LIBRARY), dir.join("../lib").join(LIBRARY)].into_iter().find(|p| p.is_file())
}

pub(super) fn dir() -> PathBuf {
    paths::root().join("Shaders")
}

fn put(file: &Path, text: &str) -> Result<()> {
    // Whole or not at all: a running game may be reading it.
    let tmp = file.with_extension("json.new");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, file)?;
    Ok(())
}

/// Hand over the settings. A running game that has the layer shows them
/// within half a second.
pub fn save(fx: &FxPrefs) -> Result<()> {
    std::fs::create_dir_all(dir())?;
    let mut v = serde_json::to_value(fx)?;
    // The layer wants places, not names.
    let preset = super::reshade::preset(&fx.preset);
    v["preset"] = serde_json::json!(preset.unwrap_or_default());
    v["shaders"] = serde_json::json!(super::reshade::packs_dir());
    put(&dir().join("settings.json"), &serde_json::to_string_pretty(&v)?)
}

/// What was last chosen in the game's own menu, if Ruvai hasn't taken it over.
fn read(file: &Path) -> Option<FxPrefs> {
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    if v["by"] != "game" {
        return None;
    }
    // The layer deals in files, we in names.
    let name = Path::new(v["preset"].as_str().unwrap_or("")).file_stem().map(|n| n.to_string_lossy().into_owned());
    v["preset"] = name.filter(|n| super::reshade::preset(n).is_some()).unwrap_or_default().into();
    serde_json::from_value(v).ok()
}

/// Take over what was chosen in the game. Cheap enough to call often.
pub fn adopt() {
    let Some(fx) = read(&dir().join("settings.json")) else { return };
    match save(&fx) {
        Ok(()) => {
            crate::settings::SETTINGS.update(|s| s.fx = fx);
        }
        Err(e) => tracing::warn!("couldn't take over the shader settings: {e:#}"),
    }
}

fn manifest(library: &Path) -> String {
    serde_json::json!({
        "file_format_version": "1.2.0",
        "layer": {
            "name": LAYER,
            "type": "GLOBAL",
            "library_path": library,
            "api_version": "1.4.303",
            "implementation_version": "1",
            "description": "Ruvai's picture effects",
            "functions": { "vkNegotiateLoaderLayerInterfaceVersion": "vkNegotiateLoaderLayerInterfaceVersion" }
        }
    })
    .to_string()
}

/// `add` at the front of a colon-separated variable, keeping what's there.
fn front(add: &str, now: Option<String>) -> String {
    match now.filter(|n| !n.is_empty()) {
        Some(n) => format!("{add}:{n}"),
        None => add.to_string(),
    }
}

fn prepare(fx: &FxPrefs) -> Result<Vec<(&'static str, String)>> {
    let library = library().context("Ruvai's shader library isn't installed")?;
    save(fx)?;
    let layers = dir().join("layer");
    std::fs::create_dir_all(&layers)?;
    put(&layers.join("ruvai_fx.json"), &manifest(&library.canonicalize()?))?;
    let var = |n| std::env::var(n).ok();
    let mut all = vec![
        ("VK_ADD_LAYER_PATH", front(&layers.display().to_string(), var("VK_ADD_LAYER_PATH"))),
        ("VK_INSTANCE_LAYERS", front(LAYER, var("VK_INSTANCE_LAYERS"))),
        // Where the runtimes find the menu's input functions.
        ("RUVAI_FX_LIBRARY", library.canonicalize()?.display().to_string()),
        ("RUVAI_FX_CONFIG", dir().join("settings.json").display().to_string()),
    ];
    // Where the menu asks for servers, friends and chat.
    if let Some(s) = crate::overlay::socket() {
        all.push(("RUVAI_OVERLAY_SOCKET", s.display().to_string()));
    }
    Ok(all)
}

/// What a runtime needs in its environment: nothing unless effects or
/// the menu in the game are on.
/// A problem here costs the effects, never the launch.
pub fn environment(fx: &FxPrefs) -> Vec<(&'static str, String)> {
    if !fx.enabled && !fx.overlay || library().is_none() {
        return vec![];
    }
    prepare(fx).unwrap_or_else(|e| {
        tracing::warn!("no shaders this time: {e:#}");
        vec![]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_means_nothing_is_loaded() {
        assert!(environment(&FxPrefs { overlay: false, ..Default::default() }).is_empty());
    }

    #[test]
    fn choices_made_in_the_game_come_back() {
        let f = std::env::temp_dir().join(format!("ruvai-fx-read-{}.json", std::process::id()));
        std::fs::write(&f, r#"{"by":"game","enabled":true,"bloom":0.5,"preset":"/x/Presets/Gone.ini","shaders":"/x","cleanMenus":true}"#).unwrap();
        let v = read(&f).unwrap();
        assert_eq!((v.enabled, v.bloom, &*v.preset), (true, 0.5, ""));
        std::fs::write(&f, r#"{"enabled":true,"bloom":0.5}"#).unwrap();
        assert!(read(&f).is_none(), "ours already");
        std::fs::remove_file(f).unwrap();
    }

    #[test]
    fn other_layers_stay() {
        assert_eq!(front("a", None), "a");
        assert_eq!(front("a", Some(String::new())), "a");
        assert_eq!(front("a", Some("b:c".into())), "a:b:c");
    }

    #[test]
    fn the_layer_gets_the_names_it_reads() {
        let v = serde_json::to_value(FxPrefs::default()).unwrap();
        let mut names: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        names.sort();
        assert_eq!(names, ["ao", "bloom", "brightness", "contrast", "dof", "enabled", "fxaa", "gamma", "grain", "hudClock", "hudCorner", "hudFps", "hudPlayed", "hudServer", "notices", "overlay", "preset", "reflect", "saturation", "sharpen", "temperature", "vibrance", "vignette"]);
    }
}
