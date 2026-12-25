//! User settings and app state. Field names match Kuro's settings.json
//! (camelCase) so Kuro backups and settings import without conversion.

use crate::store::JsonFile;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type FlagValue = serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub multi_instance: bool,
    /// 0 = Roblox default.
    pub fps_cap: u32,
    pub channel: String,
    pub fast_flags: BTreeMap<String, FlagValue>,
    pub close_to_tray: bool,
    pub discord_rpc: bool,
    pub auto_update: bool,
    pub close_on_leave: bool,
    pub auto_reconnect: bool,
    pub rejoin_on_crash: bool,
    pub account_watch: bool,
    pub rename_windows: bool,
    pub discord_client_id: String,
    pub anti_afk: AntiAfk,
    pub mods: ModPresets,
    pub macros: Vec<Macro>,
    pub theme: String,
    pub custom_accent: String,
    pub glass: bool,
    pub sidebar: SidebarPrefs,
    pub notifications: NotificationPrefs,
    pub profiles: Vec<LaunchProfile>,
    pub browser_launch: bool,
    pub app_auto_update: bool,
    pub overlay_hotkey: String,
    pub mod_generator: ModGeneratorPrefs,
    pub watchlist: Vec<WatchedPlayer>,
    pub smart_rejoin: bool,
    pub session_timer: SessionTimer,
    pub price_alerts: bool,
    pub game_update_alerts: bool,

    // ── Ruvai-only ──────────────────────────────────────────────────────
    /// Which engine runs the game: "auto", "windows-player", "mac-player",
    /// "droid" (Ruvai's own runtime for Roblox's Android app, Linux) or
    /// "ruvai-mac" (Roblox's macOS app on Linux).
    /// An old "sober" setting falls back to the platform default.
    pub engine: String,
    /// Keep Roblox files, auth and DNS warm so launches start fast.
    pub warm_start: bool,
    /// Ruvai Droid: Roblox's console (TV) interface, made for a controller.
    pub console_ui: bool,
    /// UI scale (1.0 = 100%).
    pub ui_scale: f32,
    /// Window layout: "rail" (icons + hubs), "rail-labels" (same, with
    /// labels), "zen" (gradient frame, floating page, pinned-games sidebar)
    /// or "classic" (Kuro's full sidebar).
    pub layout: String,
    /// The account bar along the bottom for picking alts (off by default:
    /// accounts live at the bottom of the rail).
    #[serde(rename = "bottomAccountBar")]
    pub account_bar: bool,
    /// Home: "spotlight" (last game, big art + avatar), "deck" (library grid
    /// with a Play deck) or "split" (avatar stage + side panel).
    pub home_style: String,
    /// Highlight colour for Play, the active page and glows ("" = the
    /// theme's own colour).
    pub highlight: String,
    /// Zen layout: hide the sidebar until the pointer reaches the left edge.
    pub zen_compact: bool,
    /// Optional parts of the app, hidden until switched on.
    pub features: Features,
    /// How the game window opens: "windowed", "fullscreen" or "borderless".
    pub window_mode: String,
    /// The display the game opens on, by connector ("DP-5"); empty for the
    /// main one.
    pub game_display: String,
    /// Soft sounds when hovering games and pressing buttons.
    pub ui_sounds: bool,
    /// 0..1.
    pub ui_sound_volume: f32,
    /// Ruvai Mac (Roblox's macOS app on Linux).
    pub mac: MacPrefs,
    /// Picture effects in the Linux runtimes.
    pub fx: FxPrefs,
}

/// Picture effects, by the names the ruvai-fx layer reads. Everything but
/// `enabled` at its default leaves the picture as it is.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct FxPrefs {
    pub enabled: bool,
    pub fxaa: bool,
    pub sharpen: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub gamma: f32,
    pub vibrance: f32,
    pub temperature: f32,
    pub vignette: f32,
    pub grain: f32,
    pub bloom: f32,
    /// These three use the game's depth.
    pub ao: f32,
    pub reflect: f32,
    pub dof: f32,
    /// The name of a ReShade preset; empty for none.
    pub preset: String,
    /// The menu in the game, with or without effects.
    pub overlay: bool,
    /// What stays on screen while playing.
    pub hud_fps: bool,
    pub hud_clock: bool,
    pub hud_played: bool,
    pub hud_server: bool,
    /// Top left, top right, bottom left, bottom right.
    pub hud_corner: u8,
    /// Show notifications in the game.
    pub notices: bool,
}

impl Default for FxPrefs {
    fn default() -> Self {
        Self {
            enabled: false,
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
            preset: String::new(),
            overlay: true,
            hud_fps: true,
            hud_clock: true,
            hud_played: false,
            hud_server: false,
            hud_corner: 2,
            notices: true,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct MacPrefs {
    /// Draw with OpenGL instead of Vulkan.
    pub opengl: bool,
    /// Pace frames to the display.
    pub display_sync: bool,
    /// The desktop's own title bar instead of a Mac-style one.
    pub system_title_bar: bool,
    /// Show Roblox's Mac menus.
    pub menu_bar: bool,
    pub mangohud: bool,
    /// Vulkan device as Mesa names it ("1002:67ef"); empty = automatic.
    pub gpu: String,
    /// Put in front of the runtime, e.g. "gamemoderun".
    pub wrapper: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Features {
    /// Trades, Portfolio, Tracked items.
    pub trading: bool,
    /// Alt tools (multi-launch, profiles, server hop) and Macros.
    pub alt_tools: bool,
    /// Mods & FastFlags.
    pub mods: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            multi_instance: true,
            fps_cap: 0,
            channel: "LIVE".into(),
            fast_flags: BTreeMap::new(),
            close_to_tray: false,
            discord_rpc: true,
            auto_update: true,
            close_on_leave: false,
            auto_reconnect: false,
            rejoin_on_crash: true,
            account_watch: true,
            rename_windows: true,
            discord_client_id: String::new(),
            anti_afk: AntiAfk::default(),
            mods: ModPresets::default(),
            macros: vec![],
            theme: "oled".into(),
            custom_accent: "#7ee0ff".into(),
            glass: true,
            sidebar: SidebarPrefs::default(),
            notifications: NotificationPrefs::default(),
            profiles: vec![],
            browser_launch: false,
            app_auto_update: true,
            overlay_hotkey: "Ctrl+Shift+K".into(),
            mod_generator: ModGeneratorPrefs::default(),
            watchlist: vec![],
            smart_rejoin: true,
            session_timer: SessionTimer::default(),
            price_alerts: true,
            game_update_alerts: true,
            engine: "auto".into(),
            warm_start: true,
            console_ui: false,
            ui_scale: 1.0,
            layout: "rail".into(),
            account_bar: false,
            home_style: "spotlight".into(),
            highlight: "#8b5cff".into(),
            zen_compact: false,
            features: Features::default(),
            window_mode: "windowed".into(),
            game_display: String::new(),
            ui_sounds: true,
            ui_sound_volume: 0.6,
            mac: MacPrefs::default(),
            fx: FxPrefs::default(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AntiAfk {
    pub enabled: bool,
    pub minutes: u32,
    pub key: String,
}
impl Default for AntiAfk {
    fn default() -> Self {
        Self { enabled: false, minutes: 15, key: "Space".into() }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ModPresets {
    pub cursor: Option<String>,
    pub old_sounds: bool,
    pub old_avatar_background: bool,
    pub mute_landing_sound: bool,
    pub custom_font: Option<String>,
    /// Skybox: a preset id (see engine::sky::PRESETS) or "custom".
    pub sky: Option<String>,
    /// Emoji set: a preset id (see engine::emoji::PRESETS) or "custom".
    pub emoji: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MacroStep {
    Key {
        key: String,
        #[serde(rename = "holdMs")]
        hold_ms: u64,
    },
    Click {
        button: String,
    },
    Wait {
        ms: u64,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Macro {
    pub id: String,
    pub name: String,
    pub hotkey: String,
    pub enabled: bool,
    /// 0 = loop until pressed again.
    pub repeat: u32,
    pub steps: Vec<MacroStep>,
}
impl Default for Macro {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "New macro".into(),
            hotkey: "F6".into(),
            enabled: true,
            repeat: 1,
            steps: vec![],
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SidebarPrefs {
    pub hidden: Vec<String>,
    pub order: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct NotificationPrefs {
    pub enabled: bool,
    pub friend_online: bool,
    pub friend_in_game: bool,
    pub friend_requests: bool,
    pub trades: bool,
    pub chat: bool,
    pub sound: bool,
}
impl Default for NotificationPrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            friend_online: true,
            friend_in_game: true,
            friend_requests: true,
            trades: true,
            chat: true,
            sound: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct LaunchProfile {
    pub id: String,
    pub name: String,
    pub user_ids: Vec<u64>,
    /// Place id / game link / private server link.
    pub target: String,
    pub job_id: Option<String>,
    /// best-fit | fullest | emptiest | random | any
    pub strategy: String,
    pub arrange_windows: bool,
}
impl Default for LaunchProfile {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "New profile".into(),
            user_ids: vec![],
            target: String::new(),
            job_id: None,
            strategy: "best-fit".into(),
            arrange_windows: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ModGeneratorPrefs {
    pub enabled: bool,
    /// solid | gradient
    pub mode: String,
    pub color1: String,
    pub color2: String,
    pub include_menus: bool,
}
impl Default for ModGeneratorPrefs {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: "solid".into(),
            color1: "#ffffff".into(),
            color2: "#7a7a7a".into(),
            include_menus: true,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct WatchedPlayer {
    pub user_id: u64,
    pub username: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionTimer {
    pub enabled: bool,
    pub minutes: u32,
}
impl Default for SessionTimer {
    fn default() -> Self {
        Self { enabled: false, minutes: 60 }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AppState {
    pub installed_version: Option<String>,
    pub installed_channel: Option<String>,
    /// Ruvai Mac's Roblox Studio.
    pub studio_version: Option<String>,
    pub active_user_id: Option<u64>,
    pub browser_tracker_id: Option<String>,
    pub onboarded: bool,
    pub previous_handlers: BTreeMap<String, String>,
    /// Pinned games (universe ids) shown first on Home.
    pub pinned: Vec<u64>,
    /// Games and items the user follows for update / price alerts.
    pub tracked_games: Vec<u64>,
    pub tracked_items: Vec<TrackedItem>,
    /// Private notes about friends, by user id.
    pub friend_notes: BTreeMap<String, String>,
    /// Named game collections.
    pub collections: Vec<Collection>,
    /// Tags on friends, by user id (alongside `friend_notes`).
    pub friend_tags: BTreeMap<String, Vec<String>>,
    /// Private notes about games, by universe id.
    pub game_notes: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct TrackedItem {
    pub item_type: String,
    pub id: u64,
    pub name: String,
    pub last_price: Option<i64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Collection {
    pub id: String,
    pub name: String,
    pub universe_ids: Vec<u64>,
}

pub static SETTINGS: JsonFile<Settings> = JsonFile::new(crate::paths::settings);
pub static STATE: JsonFile<AppState> = JsonFile::new(crate::paths::state);

pub fn settings() -> Settings {
    SETTINGS.get()
}
pub fn state() -> AppState {
    STATE.get()
}

/// The effective FastFlags for a launch: the user's flags plus the FPS cap.
pub fn effective_flags(s: &Settings) -> BTreeMap<String, FlagValue> {
    let mut flags = s.fast_flags.clone();
    if s.fps_cap > 0 {
        flags.insert("DFIntTaskSchedulerTargetFps".into(), s.fps_cap.into());
    }
    flags
}

/// The FastFlags for the Mac version on Linux. Desktop Roblox drops flags that
/// aren't on its server's list, and the view distance multiplier isn't on it,
/// so a quality level locked to go with that would bring nothing here: quality
/// is then the game's own setting.
pub fn mac_flags(s: &Settings) -> BTreeMap<String, FlagValue> {
    let mut flags = effective_flags(s);
    if flags.remove("FIntFRMDrawDistanceScalePercent").is_some() {
        flags.remove("DFIntDebugFRMQualityLevelOverride");
    }
    flags
}

/// Flags older Ruvai presets set that do nothing in game: the first four
/// aren't in this Roblox engine at all, and the view-distance one is in the
/// engine but not on Roblox's allowlist, so Roblox drops it.
const DEAD_FLAGS: [&str; 5] = [
    "DFFlagDebugRenderForceTechnologyVoxel",
    "FIntRenderShadowIntensity",
    "DFFlagTextureQualityOverrideEnabled",
    "DFIntTextureQualityOverride",
    "DFIntFRMFinalDistanceMinStuds",
];

/// One-time clean-up at start-up: drop flags that do nothing. Returns true
/// if it changed anything.
pub fn needs_flag_migration() -> bool {
    let s = settings();
    DEAD_FLAGS.iter().any(|f| s.fast_flags.contains_key(*f))
}

pub fn migrate_flags(s: &mut Settings) -> bool {
    let before = s.fast_flags.len();
    for f in DEAD_FLAGS {
        s.fast_flags.remove(f);
    }
    s.fast_flags.len() != before
}

/// Accept a flag value typed into a text box: true/false, numbers, else string.
pub fn parse_flag_value(text: &str) -> FlagValue {
    let t = text.trim();
    match t.to_ascii_lowercase().as_str() {
        "true" => return true.into(),
        "false" => return false.into(),
        _ => {}
    }
    if let Ok(i) = t.parse::<i64>() {
        return i.into();
    }
    t.to_string().into()
}

pub fn flag_value_text(v: &FlagValue) -> String {
    match v {
        FlagValue::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod migrate_tests {
    use super::*;

    #[test]
    fn the_mac_version_isnt_locked_to_droids_low_quality() {
        let mut s = Settings::default();
        s.fast_flags.insert("DFIntDebugFRMQualityLevelOverride".into(), 1.into());
        s.fast_flags.insert("FIntFRMDrawDistanceScalePercent".into(), 20000.into());
        assert!(mac_flags(&s).is_empty());
        assert_eq!(effective_flags(&s).len(), 2);
    }

    #[test]
    fn dead_flags_are_dropped_and_real_ones_kept() {
        let mut s = Settings::default();
        s.fast_flags.insert("DFFlagDebugRenderForceTechnologyVoxel".into(), true.into());
        s.fast_flags.insert("DFIntDebugFRMQualityLevelOverride".into(), 1.into());
        s.fast_flags.insert("DFIntFRMFinalDistanceMinStuds".into(), 1500.into());
        s.fast_flags.insert("DFIntTextureQualityOverride".into(), 0.into());
        assert!(migrate_flags(&mut s));
        assert_eq!(s.fast_flags.len(), 1);
        assert_eq!(s.fast_flags["DFIntDebugFRMQualityLevelOverride"], FlagValue::from(1));
        assert!(!migrate_flags(&mut s));
    }

}
