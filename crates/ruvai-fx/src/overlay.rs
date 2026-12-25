//! The menu in the game: the server, others to join, friends, chat, and
//! choosing looks, presets and strengths while playing.
//!
//! The layer never sees a keyboard or mouse. Ruvai's runtimes hand their
//! input to the `ruvai_fx_*` functions below before the game gets it, and
//! keep from the game what those answer `true` to.

use crate::config::Config;
use ash::vk;
use crate::tabs::{self, Live, TABS, Tab, pill};
use egui::{Color32, Pos2, RichText, pos2, vec2};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const ACCENT: Color32 = Color32::from_rgb(139, 92, 255);

enum In {
    Move,
    Button(u32, bool),
    Wheel(f32, f32),
    Key(egui::Key, u32),
    Text(char),
}

struct Input {
    queue: Vec<(In, Pos2)>,
    /// Where the pointer is, as a share of the window.
    at: Pos2,
    /// Presses that were kept from the game; so are their releases.
    keys: Vec<u32>,
    buttons: Vec<u32>,
    /// Keys the game has seen go down and not come up.
    theirs: Vec<u32>,
    /// When the layer last drew; a menu nobody draws mustn't take input.
    drew: Option<Instant>,
}

static INPUT: Mutex<Input> = Mutex::new(Input { queue: vec![], at: pos2(0.5, 0.5), keys: vec![], buttons: vec![], theirs: vec![], drew: None });
static OPEN: AtomicBool = AtomicBool::new(false);
/// A text field in it has the keyboard.
static TYPING: AtomicBool = AtomicBool::new(false);
static LIVE: Mutex<Option<Live>> = Mutex::new(None);
/// A runtime that hands over input is there.
static CONNECTED: AtomicBool = AtomicBool::new(false);

fn input() -> MutexGuard<'static, Input> {
    INPUT.lock().unwrap_or_else(|e| e.into_inner())
}

impl Input {
    fn alive(&self) -> bool {
        self.drew.is_some_and(|t| t.elapsed() < Duration::from_secs(1))
    }

    fn open(&self) -> bool {
        OPEN.load(Relaxed) && self.alive()
    }

    fn push(&mut self, e: In) {
        // Nobody may be taking them for a moment, as during loading.
        if self.queue.len() < 512 {
            self.queue.push((e, self.at));
        }
    }
}

fn edits(key: u32) -> Option<egui::Key> {
    Some(match key {
        8 => egui::Key::Backspace,
        13 => egui::Key::Enter,
        127 => egui::Key::Delete,
        0x101 => egui::Key::ArrowLeft,
        0x102 => egui::Key::ArrowRight,
        0x103 => egui::Key::Home,
        0x104 => egui::Key::End,
        _ => return None,
    })
}

/// `key`: E as `'e'`, 27 Escape, 8 Backspace, 13 Enter, 127 Delete, 0x101 to
/// 0x104 Left, Right, Home and End; any other as 0x10000 and its own code, to
/// tell it from the rest. `mods`: 1 Shift, 2 Control, 4 Alt. Held keys may
/// repeat.
#[unsafe(no_mangle)]
pub extern "C" fn ruvai_fx_key(key: u32, down: bool, mods: u32) -> bool {
    CONNECTED.store(true, Relaxed);
    let mut i = input();
    if !down {
        i.theirs.retain(|k| *k != key);
        let held = i.keys.iter().position(|k| *k == key);
        held.map(|h| i.keys.swap_remove(h));
        return held.is_some();
    }
    let typing = i.open() && TYPING.load(Relaxed);
    let again = i.keys.contains(&key);
    if again && !typing {
        return true;
    }
    let toggle = !again && (key == 'e' as u32 && mods & 3 == 3 && i.alive() || key == 27 && i.open());
    if toggle {
        OPEN.fetch_xor(true, Relaxed);
        TYPING.store(false, Relaxed);
    } else if !typing || i.theirs.contains(&key) {
        // The game's: walking goes on with the menu open.
        if !i.theirs.contains(&key) && i.theirs.len() < 64 {
            i.theirs.push(key);
        }
        return false;
    } else if let Some(k) = edits(key) {
        i.push(In::Key(k, mods));
    }
    if !again {
        i.keys.push(key);
    }
    true
}

/// The character a key that was kept from the game stands for, 0 for none.
/// Answers whether something is being typed into.
#[unsafe(no_mangle)]
pub extern "C" fn ruvai_fx_text(c: u32) -> bool {
    let mut i = input();
    let typing = i.open() && TYPING.load(Relaxed);
    if let Some(c) = char::from_u32(c).filter(|c| typing && !c.is_control()) {
        i.push(In::Text(c));
    }
    typing
}

/// Position in a window of `w` by `h`; only the movement counts while the
/// game holds the pointer in place (`held`).
#[unsafe(no_mangle)]
pub extern "C" fn ruvai_fx_motion(x: f32, y: f32, dx: f32, dy: f32, w: f32, h: f32, held: bool) -> bool {
    CONNECTED.store(true, Relaxed);
    let mut i = input();
    let open = i.open();
    if !(w > 0.0 && h > 0.0) || held && !open {
        return open;
    }
    let to = if held { i.at + vec2(dx / w, dy / h) } else { pos2(x / w, y / h) };
    if to.x.is_finite() && to.y.is_finite() {
        i.at = to.clamp(pos2(0.0, 0.0), pos2(1.0, 1.0));
    }
    if open {
        i.push(In::Move);
    }
    open
}

/// 1 left, 2 middle, 3 right.
#[unsafe(no_mangle)]
pub extern "C" fn ruvai_fx_button(button: u32, down: bool) -> bool {
    let mut i = input();
    let held = i.buttons.iter().position(|b| *b == button);
    if !down {
        // One pressed before the menu opened is the game's to let go.
        let Some(at) = held else { return false };
        i.buttons.swap_remove(at);
        i.push(In::Button(button, false));
        return true;
    }
    if !i.open() {
        return false;
    }
    if held.is_none() {
        i.buttons.push(button);
    }
    i.push(In::Button(button, true));
    true
}

/// In notches; up and right are positive.
#[unsafe(no_mangle)]
pub extern "C" fn ruvai_fx_wheel(dx: f32, dy: f32) -> bool {
    let mut i = input();
    let open = i.open();
    if open && dx.is_finite() && dy.is_finite() {
        i.push(In::Wheel(dx, dy));
    }
    open
}

/// Looks by name, as Ruvai's own page has them: sharpen, contrast,
/// saturation, vibrance, temperature, vignette, grain, bloom, ambient
/// shadows, reflections, background blur.
const LOOKS: [(&str, [f32; 11]); 7] = [
    ("Neutral", [0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Crisp", [0.6, 1.05, 1.0, 0.15, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Vivid", [0.4, 1.1, 1.15, 0.4, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Warm film", [0.2, 1.08, 0.95, 0.1, 0.35, 0.35, 0.2, 0.2, 0.0, 0.0, 0.0]),
    ("Cold night", [0.3, 1.12, 0.85, 0.0, -0.45, 0.45, 0.1, 0.25, 0.0, 0.0, 0.0]),
    ("Realistic", [0.3, 1.06, 1.05, 0.2, 0.05, 0.1, 0.0, 0.25, 0.7, 0.5, 0.0]),
    ("Cinematic", [0.3, 1.1, 1.0, 0.2, 0.15, 0.3, 0.08, 0.35, 0.8, 0.6, 0.4]),
];

fn look(c: &Config, v: &[f32; 11]) -> Config {
    Config {
        sharpen: v[0],
        contrast: v[1],
        saturation: v[2],
        vibrance: v[3],
        temperature: v[4],
        vignette: v[5],
        grain: v[6],
        bloom: v[7],
        ao: v[8],
        reflect: v[9],
        dof: v[10],
        brightness: 0.0,
        gamma: 1.0,
        ..c.clone()
    }
}

/// What to draw this frame.
pub struct Drawing {
    pub shapes: Arc<Vec<egui::ClippedPrimitive>>,
    pub textures: egui::TexturesDelta,
    pub scale: f32,
}

/// It objects to being dropped unused, as it is when something fails.
impl Drop for Drawing {
    fn drop(&mut self) {
        self.textures.clear();
    }
}

pub struct Menu {
    ctx: egui::Context,
    started: Instant,
    last: Instant,
    fps: f32,
    first: Option<Instant>,
    presets: Vec<PathBuf>,
    looked: Option<Instant>,
    /// The frame rate as shown, and since when.
    said: (f32, Option<Instant>),
    /// What was last laid out, which will do for a while.
    kept: Option<Kept>,
}

struct Kept {
    shapes: Arc<Vec<egui::ClippedPrimitive>>,
    scale: f32,
    until: Instant,
    size: vk::Extent2D,
    config: Config,
    notices: bool,
}

/// How often the frame rate and the rest of the small display change.
const REFRESH: Duration = Duration::from_millis(500);

impl Default for Menu {
    fn default() -> Self {
        let ctx = egui::Context::default();
        ctx.all_styles_mut(|s| {
            s.visuals = egui::Visuals::dark();
            let v = &mut s.visuals;
            v.window_fill = Color32::from_rgba_unmultiplied(10, 10, 12, 240);
            v.window_stroke = egui::Stroke::new(1.0, Color32::from_gray(44));
            v.window_corner_radius = 12.into();
            v.selection.bg_fill = ACCENT;
            v.selection.stroke.color = Color32::WHITE;
            v.slider_trailing_fill = true;
            for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
                w.corner_radius = 8.into();
            }
            s.spacing.item_spacing = vec2(6.0, 6.0);
            s.spacing.button_padding = vec2(10.0, 5.0);
            s.spacing.slider_width = 190.0;
            s.interaction.selectable_labels = false;
        });
        let now = Instant::now();
        Self { ctx, started: now, last: now, fps: 0.0, first: None, presets: vec![], looked: None, said: (0.0, None), kept: None }
    }
}

const WIDTH: f32 = 520.0;

/// Open it at one of its tabs, for the pictures `examples/menushot.rs` takes.
#[doc(hidden)]
pub fn open_at(tab: usize) {
    LIVE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().tab = TABS[tab].0;
    OPEN.store(true, Relaxed);
}

/// Whether anything of the small display is on.
fn hud(c: &Config) -> bool {
    c.hud_fps || c.hud_clock || c.hud_played || c.hud_server
}

const HINT: Duration = Duration::from_secs(8);

impl Menu {
    /// Whether there is anything to draw. Called once for every frame shown.
    pub fn wanted(&mut self, c: &Config) -> bool {
        let now = Instant::now();
        let took = (now - self.last).as_secs_f32();
        self.last = now;
        if took > 0.0 {
            // Settles over about half a second at any frame rate.
            let part = (took * 4.0).min(1.0);
            self.fps += (1.0 / took - self.fps) * if self.fps == 0.0 { 1.0 } else { part };
        }
        input().drew = Some(now);
        crate::link::start();
        let mut live = LIVE.lock().unwrap_or_else(|e| e.into_inner());
        let live = live.get_or_insert_default();
        live.frame(took);
        live.listen();
        if CONNECTED.load(Relaxed) {
            self.first.get_or_insert(now);
        }
        let shown = CONNECTED.load(Relaxed) && (hud(c) || c.notices && live.notices());
        shown || OPEN.load(Relaxed) || self.first.is_some_and(|t| t.elapsed() < HINT)
    }

    /// Run the menu for a frame, changing `c` as asked.
    pub fn run(&mut self, size: vk::Extent2D, c: &mut Config, folder: Option<PathBuf>, busy: bool, failed: usize) -> Drawing {
        let now = Instant::now();
        let notices = c.notices && LIVE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|l| l.notices());
        // The open menu follows the mouse; the small display needn't be laid
        // out anew for every frame.
        if OPEN.load(Relaxed) {
            self.kept = None;
        } else if let Some(k) = self.kept.as_ref().filter(|k| now < k.until && k.size == size && k.config == *c && k.notices == notices) {
            return Drawing { shapes: k.shapes.clone(), textures: Default::default(), scale: k.scale };
        }
        if self.said.1.is_none_or(|t| now - t >= REFRESH) {
            self.said = (self.fps, Some(now));
        }
        let (w, h) = (size.width as f32, size.height as f32);
        let scale = (h / 1080.0).clamp(0.75, 4.0);
        let screen = vec2(w, h) / scale;
        let (queue, at) = {
            let mut i = input();
            (std::mem::take(&mut i.queue), i.at)
        };
        let place = |p: Pos2| pos2(p.x * screen.x, p.y * screen.y);
        let open = OPEN.load(Relaxed);
        let events = queue
            .into_iter()
            .map(|(e, at)| match e {
                In::Move => egui::Event::PointerMoved(place(at)),
                In::Button(b, pressed) => egui::Event::PointerButton {
                    pos: place(at),
                    button: match b {
                        1 => egui::PointerButton::Primary,
                        3 => egui::PointerButton::Secondary,
                        _ => egui::PointerButton::Middle,
                    },
                    pressed,
                    modifiers: Default::default(),
                },
                In::Wheel(x, y) => egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: vec2(x, y),
                    modifiers: Default::default(),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                },
                In::Key(key, mods) => egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers { shift: mods & 1 != 0, ctrl: mods & 2 != 0, alt: mods & 4 != 0, command: mods & 2 != 0, ..Default::default() },
                },
                In::Text(c) => egui::Event::Text(c.into()),
            })
            .collect();
        let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, screen)), time: Some(self.started.elapsed().as_secs_f64()), events, focused: true, ..Default::default() };
        if open && self.looked.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            self.looked = Some(Instant::now());
            self.presets = folder.map(|f| f.join("Presets")).and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "ini")).collect();
            self.presets.sort();
        }
        let (fps, presets) = (self.said.0, &self.presets);
        let hint = self.first.is_some_and(|t| t.elapsed() < HINT);
        let mut live = LIVE.lock().unwrap_or_else(|e| e.into_inner());
        let live = live.get_or_insert_default();
        let ctx = self.ctx.clone();
        ctx.set_pixels_per_point(scale);
        let out = ctx.run_ui(raw, |ui| {
            let ctx = ui.ctx().clone();
            if hud(c) {
                let (at, by) = [
                    (egui::Align2::LEFT_TOP, vec2(12.0, 12.0)),
                    (egui::Align2::RIGHT_TOP, vec2(-12.0, 12.0)),
                    (egui::Align2::LEFT_BOTTOM, vec2(12.0, -12.0)),
                    (egui::Align2::RIGHT_BOTTOM, vec2(-12.0, -12.0)),
                ][usize::from(c.hud_corner.min(3))];
                egui::Area::new(egui::Id::unique("hud")).anchor(at, by).interactable(false).show(&ctx, |ui| {
                    egui::Frame::new().fill(Color32::from_black_alpha(150)).corner_radius(8).inner_margin(egui::Margin::symmetric(10, 5)).show(ui, |ui| live.hud(ui, c, fps));
                });
            }
            if c.notices && live.notices() {
                live.toasts(&ctx);
            }
            if open {
                egui::Window::new("ruvai-fx").title_bar(false).default_pos(pos2(28.0, 28.0)).default_width(WIDTH).resizable(false).frame(egui::Frame::window(&ctx.global_style()).inner_margin(16)).show(&ctx, |ui| contents(ui, live, c, presets, fps, busy, failed));
                pointer(&ctx, place(at));
            } else if hint {
                egui::Area::new(egui::Id::unique("hint")).fixed_pos(pos2(28.0, 28.0)).show(&ctx, |ui| {
                    egui::Frame::window(ui.style()).inner_margin(12).show(ui, |ui| ui.label(RichText::new("Ctrl + Shift + E opens Ruvai's menu").size(14.0).color(Color32::WHITE)));
                });
            }
        });
        TYPING.store(open && OPEN.load(Relaxed) && ctx.egui_wants_keyboard_input(), Relaxed);
        let shapes = Arc::new(ctx.tessellate(out.shapes, out.pixels_per_point));
        if !open {
            // Sooner while something fades in.
            let wait = out.viewport_output.values().map(|v| v.repaint_delay).min().unwrap_or(REFRESH).min(REFRESH);
            self.kept = Some(Kept { shapes: shapes.clone(), scale: out.pixels_per_point, until: now + wait, size, config: c.clone(), notices });
        }
        Drawing { shapes, textures: out.textures_delta, scale: out.pixels_per_point }
    }
}

/// The game hides the system's pointer and draws its own, which stands still
/// while the menu has the mouse.
fn pointer(ctx: &egui::Context, at: Pos2) {
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Debug, egui::Id::unique("pointer")));
    let q = |x: f32, y: f32| at + vec2(x, y);
    let edge = egui::Stroke::new(1.5, Color32::BLACK);
    p.add(egui::Shape::convex_polygon(vec![q(0.0, 0.0), q(0.0, 17.0), q(4.5, 13.0)], Color32::WHITE, egui::Stroke::NONE));
    p.add(egui::Shape::convex_polygon(vec![q(0.0, 0.0), q(4.5, 13.0), q(12.0, 12.5)], Color32::WHITE, egui::Stroke::NONE));
    p.add(egui::Shape::closed_line(vec![q(0.0, 0.0), q(0.0, 17.0), q(4.5, 13.0), q(12.0, 12.5)], edge));
}

fn title(ui: &mut egui::Ui, text: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(text).size(13.0).color(Color32::from_gray(150)));
}

fn contents(ui: &mut egui::Ui, live: &mut Live, c: &mut Config, presets: &[PathBuf], fps: f32, busy: bool, failed: usize) {
    ui.set_width(WIDTH);
    ui.horizontal(|ui| {
        for (tab, name) in TABS {
            if pill(ui, name, live.tab == tab) {
                live.tab = tab;
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Close").clicked() {
                OPEN.store(false, Relaxed);
            }
        });
    });
    ui.add_space(8.0);
    let height = ui.ctx().content_rect().height() - 170.0;
    match live.tab {
        Tab::Shaders => shaders(ui, c, presets, height, busy, failed),
        Tab::Options => tabs::options(ui, c),
        _ => live.show(ui, fps, height),
    }
    ui.add_space(6.0);
    ui.label(RichText::new("Ctrl + Shift + E or Esc closes this").size(12.0).color(tabs::MUTE));
}

fn shaders(ui: &mut egui::Ui, c: &mut Config, presets: &[PathBuf], height: f32, busy: bool, failed: usize) {
    ui.checkbox(&mut c.enabled, "Shaders on");
    ui.add_enabled_ui(c.enabled, |ui| {
        egui::ScrollArea::vertical().max_height(height.max(120.0)).show(ui, |ui| {
            title(ui, "ReShade preset");
            ui.horizontal_wrapped(|ui| {
                if pill(ui, "None", c.preset.is_empty()) {
                    c.preset.clear();
                }
                for p in presets {
                    let path = p.to_string_lossy();
                    if pill(ui, &p.file_stem().unwrap_or_default().to_string_lossy(), c.preset == path) {
                        c.preset = path.into_owned();
                    }
                }
            });
            if busy {
                ui.label(RichText::new("Loading…").color(Color32::from_gray(170)));
            } else if failed > 0 {
                ui.label(RichText::new(format!("{failed} of its files didn't load. Ruvai's shader page says why.")).color(Color32::from_rgb(250, 180, 90)));
            }
            title(ui, "Look");
            ui.horizontal_wrapped(|ui| {
                for (name, v) in &LOOKS {
                    let l = look(c, v);
                    if pill(ui, name, *c == l) {
                        *c = l;
                    }
                }
            });
            title(ui, "Strengths");
            egui::Grid::new("strengths").num_columns(2).spacing(vec2(14.0, 6.0)).show(ui, |ui| {
                for (name, v, lo, hi) in [
                    ("Reflections", &mut c.reflect, 0.0, 1.0),
                    ("Ambient shadows", &mut c.ao, 0.0, 1.0),
                    ("Background blur", &mut c.dof, 0.0, 1.0),
                    ("Bloom", &mut c.bloom, 0.0, 1.0),
                    ("Sharpen", &mut c.sharpen, 0.0, 1.0),
                    ("Brightness", &mut c.brightness, -0.5, 0.5),
                    ("Contrast", &mut c.contrast, 0.5, 1.5),
                    ("Gamma", &mut c.gamma, 0.5, 2.0),
                    ("Saturation", &mut c.saturation, 0.0, 2.0),
                    ("Vibrance", &mut c.vibrance, -1.0, 1.0),
                    ("Temperature", &mut c.temperature, -1.0, 1.0),
                    ("Vignette", &mut c.vignette, 0.0, 1.0),
                    ("Film grain", &mut c.grain, 0.0, 1.0),
                ] {
                    ui.label(name);
                    ui.add(egui::Slider::new(v, lo..=hi).step_by(0.01).fixed_decimals(2));
                    ui.end_row();
                }
            });
            ui.checkbox(&mut c.fxaa, "Smooth edges (FXAA)");
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The only test here, as the input is shared by the whole program.
    #[test]
    fn everything_in_it_can_be_clicked_and_the_game_keeps_what_is_its_own() {
        let dir = std::env::temp_dir().join(format!("ruvai-fx-menu-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Presets")).unwrap();
        std::fs::write(dir.join("Presets/Mine.ini"), "").unwrap();
        let size = vk::Extent2D { width: 1920, height: 1080 };
        let mut m = Menu::default();
        let mut c = Config::default();
        let e = 'e' as u32;

        // Nobody draws yet, so it can't open.
        assert!(!ruvai_fx_key(e, true, 3));
        assert!(m.wanted(&c), "says how to open it at first");
        assert!(!ruvai_fx_key(e, false, 0));
        assert!(!ruvai_fx_key(e, true, 0) && !ruvai_fx_key(27, true, 0));
        assert!(!ruvai_fx_key(e, false, 0) && !ruvai_fx_key(27, false, 0));
        assert!(!ruvai_fx_button(1, true) && !ruvai_fx_wheel(0.0, 1.0) && !ruvai_fx_motion(5.0, 5.0, 0.0, 0.0, 1920.0, 1080.0, false));
        assert!(ruvai_fx_key(e, true, 3) && ruvai_fx_key(e, true, 3) && ruvai_fx_key(e, false, 3));
        assert!(!ruvai_fx_key(e, false, 0) && !ruvai_fx_key(0x10011, true, 0), "walking goes on");
        // Pressed before it opened: the game hears of the release.
        assert!(!ruvai_fx_button(1, false));

        LIVE.lock().unwrap().as_mut().unwrap().tab = Tab::Shaders;
        let mut found = std::collections::BTreeSet::new();
        for y in (36..700).step_by(9) {
            for x in (40..570).step_by(24) {
                OPEN.store(true, Relaxed);
                m.wanted(&c);
                let mut now = Config::default();
                assert!(ruvai_fx_motion(x as f32, y as f32, 0.0, 0.0, 1920.0, 1080.0, false));
                m.run(size, &mut now, Some(dir.clone()), false, 0);
                assert!(ruvai_fx_button(1, true));
                m.run(size, &mut now, Some(dir.clone()), false, 0);
                assert!(ruvai_fx_button(1, false));
                m.run(size, &mut now, Some(dir.clone()), false, 0);
                LIVE.lock().unwrap().as_mut().unwrap().tab = Tab::Shaders;
                if !OPEN.load(Relaxed) {
                    found.insert("closed".to_string());
                }
                if !now.enabled {
                    found.insert("off".into());
                }
                if now.preset.ends_with("Mine.ini") {
                    found.insert("preset".into());
                }
                for (name, v) in &LOOKS[1..] {
                    if now == look(&Config::default(), v) {
                        found.insert(name.to_string());
                    }
                }
                if now.reflect > 0.0 && now.ao == 0.0 {
                    found.insert("slider".into());
                }
            }
        }
        let all: Vec<_> = found.iter().map(|s| s.as_str()).collect();
        assert_eq!(all, ["Cinematic", "Cold night", "Crisp", "Realistic", "Vivid", "Warm film", "closed", "off", "preset", "slider"]);

        // Closed, the small display is laid out twice a second, not every frame.
        OPEN.store(false, Relaxed);
        let mut last = m.run(size, &mut c, None, false, 0).shapes.clone();
        let mut laid = 0;
        let from = Instant::now();
        while from.elapsed() < Duration::from_millis(1700) {
            m.wanted(&c);
            let next = m.run(size, &mut c, None, false, 0).shapes.clone();
            assert!(!next.is_empty());
            // The first moments fade in.
            laid += u32::from(from.elapsed() > Duration::from_millis(500) && !Arc::ptr_eq(&next, &last));
            last = next;
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!((2..=3).contains(&laid), "laid out {laid} times in 1.2 s");
        c.hud_clock = !c.hud_clock;
        assert!(!Arc::ptr_eq(&m.run(size, &mut c, None, false, 0).shapes, &last), "a change shows at once");

        // Held in place by the game, the pointer still moves here.
        OPEN.store(true, Relaxed);
        m.wanted(&c);
        ruvai_fx_motion(960.0, 540.0, 0.0, 0.0, 1920.0, 1080.0, false);
        assert!(ruvai_fx_motion(960.0, 540.0, 96.0, -54.0, 1920.0, 1080.0, true));
        assert!((input().at - pos2(0.55, 0.45)).length() < 1e-4);
        // Typing: W was down before, so the game still hears of it.
        TYPING.store(true, Relaxed);
        assert!(!ruvai_fx_key(0x10011, true, 0) && !ruvai_fx_key(0x10011, false, 0));
        assert!(ruvai_fx_key(0x10011, true, 0) && ruvai_fx_text('w' as u32) && ruvai_fx_key(0x10011, true, 0) && ruvai_fx_key(0x10011, false, 0));
        assert!(ruvai_fx_key(8, true, 0) && ruvai_fx_key(8, false, 0));
        let kinds: Vec<_> = input().queue.iter().rev().take(2).map(|e| matches!(e.0, In::Key(egui::Key::Backspace, 0))).collect();
        assert_eq!(kinds, [true, false]);
        assert!(ruvai_fx_key(27, true, 0) && ruvai_fx_key(27, false, 0) && !OPEN.load(Relaxed));
        m.run(size, &mut c, None, false, 0);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
