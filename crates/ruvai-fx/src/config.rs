//! The settings file, and noticing when it changes.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

/// Every value at its default leaves the picture as it is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub enabled: bool,
    /// Smooths jagged edges.
    pub fxaa: bool,
    /// Contrast-adaptive sharpening, 0 to 1.
    pub sharpen: f32,
    /// Added to every colour, -1 to 1.
    pub brightness: f32,
    /// 1 = unchanged, for these three.
    pub contrast: f32,
    pub saturation: f32,
    pub gamma: f32,
    /// Saturates dull colours more than vivid ones, -1 to 1.
    pub vibrance: f32,
    /// Cool (-1) to warm (1).
    pub temperature: f32,
    /// Darker corners, 0 to 1.
    pub vignette: f32,
    /// Film grain, 0 to 1.
    pub grain: f32,
    /// Glow around bright places, 0 to 1.
    pub bloom: f32,
    /// These three need the game's depth. Ambient shadows, 0 to 1.
    pub ao: f32,
    /// Reflections, 0 to 1.
    pub reflect: f32,
    /// Blur away from the middle's distance, 0 to 1.
    pub dof: f32,
    /// Leave the game's menus and text as they are.
    pub clean_menus: bool,
    /// A ReShade preset to run, and the folder its shaders are under.
    pub preset: String,
    pub shaders: String,
    /// The menu in the game, and all the rest here with it. It works with
    /// the effects off too.
    pub overlay: bool,
    /// What stays on screen: frame rate, time, how long in this server and
    /// where that is.
    pub hud_fps: bool,
    pub hud_clock: bool,
    pub hud_played: bool,
    pub hud_server: bool,
    /// Top left, top right, bottom left, bottom right.
    pub hud_corner: u8,
    /// Show Ruvai's notifications.
    pub notices: bool,
    /// Show the depth instead of the picture, for setting up.
    pub show_depth: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            fxaa: false,
            sharpen: 0.0,
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            gamma: 1.0,
            vibrance: 0.0,
            temperature: 0.0,
            vignette: 0.0,
            grain: 0.0,
            bloom: 0.0,
            ao: 0.0,
            reflect: 0.0,
            dof: 0.0,
            clean_menus: true,
            preset: String::new(),
            shaders: String::new(),
            overlay: true,
            hud_fps: true,
            hud_clock: true,
            hud_played: false,
            hud_server: false,
            hud_corner: 2,
            notices: true,
            show_depth: false,
        }
    }
}

fn limit(v: &mut f32, lo: f32, hi: f32, default: f32) {
    *v = if v.is_finite() { v.clamp(lo, hi) } else { default };
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, serde_json::Error> {
        let mut c: Self = serde_json::from_str(text)?;
        limit(&mut c.sharpen, 0.0, 1.0, 0.0);
        limit(&mut c.brightness, -1.0, 1.0, 0.0);
        limit(&mut c.contrast, 0.0, 3.0, 1.0);
        limit(&mut c.saturation, 0.0, 3.0, 1.0);
        limit(&mut c.gamma, 0.2, 5.0, 1.0);
        limit(&mut c.vibrance, -1.0, 1.0, 0.0);
        limit(&mut c.temperature, -1.0, 1.0, 0.0);
        limit(&mut c.vignette, 0.0, 1.0, 0.0);
        limit(&mut c.grain, 0.0, 1.0, 0.0);
        limit(&mut c.bloom, 0.0, 1.0, 0.0);
        limit(&mut c.ao, 0.0, 1.0, 0.0);
        limit(&mut c.reflect, 0.0, 1.0, 0.0);
        limit(&mut c.dof, 0.0, 1.0, 0.0);
        Ok(c)
    }

    pub fn needs_depth(&self) -> bool {
        self.enabled && (self.ao > 0.0 || self.reflect > 0.0 || self.dof > 0.0 || self.show_depth)
    }

    /// Whether the colour pass would change anything.
    pub fn colours(&self) -> bool {
        let d = Self::default();
        (self.brightness, self.contrast, self.saturation, self.gamma) != (d.brightness, d.contrast, d.saturation, d.gamma)
            || (self.vibrance, self.temperature, self.vignette, self.grain) != (0.0, 0.0, 0.0, 0.0)
    }
}

/// The settings as the file has them, looked at twice a second at most.
pub struct Watched {
    path: Option<PathBuf>,
    looked: Option<Instant>,
    /// When the file was last changed, and its size.
    seen: Option<(SystemTime, u64)>,
    config: Config,
    /// Changed in the game and not written yet, since when.
    unsaved: Option<Instant>,
    snapshot: Option<PathBuf>,
}

impl Watched {
    pub fn new(path: Option<PathBuf>) -> Self {
        // Nothing to show without a file.
        Self { path, looked: None, seen: None, config: Config { enabled: false, overlay: false, ..Config::default() }, unsaved: None, snapshot: None }
    }

    /// The settings file's own folder.
    pub fn folder(&self) -> Option<PathBuf> {
        self.path.as_ref()?.parent().map(Into::into)
    }

    /// Changed from the menu in the game. Written once it's been still for a
    /// moment, so dragging a slider doesn't write for every step.
    pub fn change(&mut self, to: Config) {
        self.config = to;
        self.unsaved = Some(Instant::now());
    }

    fn write(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else { return Ok(()) };
        let old = std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok());
        let mut all = old.unwrap_or_else(|| serde_json::json!({}));
        let serde_json::Value::Object(new) = serde_json::to_value(&self.config)? else { return Ok(()) };
        if !all.is_object() {
            all = serde_json::json!({});
        }
        all.as_object_mut().unwrap().extend(new);
        // Tells Ruvai to take these over as its own.
        all["by"] = "game".into();
        let part = path.with_extension("game.new");
        std::fs::write(&part, serde_json::to_string_pretty(&all)?)?;
        std::fs::rename(&part, path)
    }

    pub fn current(&mut self, now: Instant) -> &Config {
        if let Some(since) = self.unsaved {
            if now.saturating_duration_since(since) < Duration::from_millis(400) {
                return &self.config;
            }
            self.unsaved = None;
            if let Err(e) = self.write() {
                eprintln!("ruvai-fx: couldn't save what was chosen in the game: {e}");
            }
        }
        if self.looked.is_none_or(|t| now.duration_since(t) >= Duration::from_millis(500)) {
            self.looked = Some(now);
            self.look();
        }
        &self.config
    }

    /// Where to save the picture, if a file named `snapshot` beside the
    /// settings asked for one. It's removed, so each asks once.
    pub fn snapshot(&mut self) -> Option<PathBuf> {
        self.snapshot.take()
    }

    fn look(&mut self) {
        let Some(path) = &self.path else { return };
        let ask = path.with_file_name("snapshot");
        if ask.exists() && std::fs::remove_file(&ask).is_ok() {
            self.snapshot = Some(path.with_file_name("snapshot.ppm"));
        }
        let Ok(meta) = std::fs::metadata(path) else { return };
        let Ok(changed) = meta.modified() else { return };
        let stamp = Some((changed, meta.len()));
        if stamp == self.seen {
            return;
        }
        self.seen = stamp;
        // A file caught half written keeps the settings from before; finishing
        // it changes the stamp again.
        match std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|t| Config::parse(&t).map_err(|e| e.to_string())) {
            Ok(c) => self.config = c,
            Err(e) => eprintln!("ruvai-fx: {} isn't usable, keeping the previous settings: {e}", path.display()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_values_change_nothing_and_wild_ones_are_limited() {
        let c = Config::parse("{}").unwrap();
        assert_eq!(c, Config::default());
        assert!(!c.colours());
        let c = Config::parse(r#"{"sharpen": 40, "gamma": 0, "contrast": 1.2}"#).unwrap();
        assert_eq!((c.sharpen, c.gamma, c.contrast), (1.0, 0.2, 1.2));
        assert!(c.colours());
    }

    #[test]
    fn what_the_game_changes_is_saved_and_the_rest_kept() {
        let f = std::env::temp_dir().join(format!("ruvai-fx-change-{}.json", std::process::id()));
        std::fs::write(&f, r#"{"sharpen":0.5,"other":7}"#).unwrap();
        let mut w = Watched::new(Some(f.clone()));
        let c = w.current(Instant::now()).clone();
        w.change(Config { bloom: 0.25, ..c });
        assert_eq!(w.current(Instant::now()).bloom, 0.25);
        assert!(!std::fs::read_to_string(&f).unwrap().contains("game"), "written too soon");
        w.current(Instant::now() + Duration::from_secs(1));
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert_eq!((&v["bloom"], &v["sharpen"], &v["other"], &v["by"]), (&0.25.into(), &0.5.into(), &7.into(), &"game".into()));
        std::fs::remove_file(f).unwrap();
    }

    #[test]
    fn a_changed_file_is_picked_up_and_a_broken_one_is_not() {
        let f = std::env::temp_dir().join(format!("ruvai-fx-config-{}.json", std::process::id()));
        let mut w = Watched::new(Some(f.clone()));
        let t = Instant::now();
        assert!(!w.current(t).enabled);
        std::fs::write(&f, r#"{"sharpen":0.5}"#).unwrap();
        assert!(!w.current(t + Duration::from_millis(100)).enabled, "looked too soon");
        assert_eq!(w.current(t + Duration::from_millis(600)).sharpen, 0.5);
        std::fs::write(&f, r#"{"sharpen":"#).unwrap();
        assert_eq!(w.current(t + Duration::from_millis(1200)).sharpen, 0.5);
        std::fs::remove_file(f).unwrap();
    }
}
