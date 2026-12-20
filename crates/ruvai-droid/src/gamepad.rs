//! Gamepads, read with SDL2's GameController API and handed to the engine
//! the way the app does on a phone with a keyboard attached.
//!
//! The app (`zj.q`, `zj.j`, `MainGameActivity.onKeyDown`):
//! - on a device's first motion: `nativeSetGamepadSupportedKeyWithGamepadType`
//!   for each of its buttons, `nativeSetGamepadSupportedMotionWithGamepadType`
//!   for its axes, then `nativeGamepadConnectEventWithGamepadType(id, type)`
//!   (type 3 Xbox, 2 DualSense, 1 DualShock, 0 other, from the name);
//! - sticks, triggers and hat as `nativeGamepadAxisEvent(id, axis, x, y, z)`;
//! - with a hardware keyboard, every key (gamepad buttons included) as
//!   `NativeGLInterface.nativePassKeyEvent(down, scan, keycode, repeat)`;
//! - `nativeGamepadDisconnectEvent(id)` when it goes away.
//!
//! libSDL2 is opened at run time (no video, so it never touches the
//! display); without it there are simply no gamepads.

use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::{Mutex, OnceLock};

/// What happened to the pads since the last [`poll`].
#[derive(Debug, Clone, PartialEq)]
pub enum PadEvent {
    Connected { id: i32, kind: i32, name: String },
    Disconnected { id: i32 },
    /// An Android `KEYCODE_BUTTON_*` / `DPAD_*` and Linux scan code.
    Button { id: i32, keycode: i32, scancode: i32, down: bool },
    /// An Android `MotionEvent.AXIS_*` group, as the app sends it.
    Axis { id: i32, axis: i32, x: f32, y: f32, z: f32 },
}

/// SDL_GameControllerButton → (Android keycode, Linux scan code).
const BUTTONS: [(i32, i32); 15] = [
    (96, 304),  // A          BUTTON_A        BTN_SOUTH
    (97, 305),  // B          BUTTON_B        BTN_EAST
    (99, 307),  // X          BUTTON_X        BTN_NORTH
    (100, 308), // Y          BUTTON_Y        BTN_WEST
    (109, 314), // BACK       BUTTON_SELECT   BTN_SELECT
    (110, 316), // GUIDE      BUTTON_MODE     BTN_MODE
    (108, 315), // START      BUTTON_START    BTN_START
    (106, 317), // LEFTSTICK  BUTTON_THUMBL   BTN_THUMBL
    (107, 318), // RIGHTSTICK BUTTON_THUMBR   BTN_THUMBR
    (102, 310), // LEFTSHOULDER  BUTTON_L1    BTN_TL
    (103, 311), // RIGHTSHOULDER BUTTON_R1    BTN_TR
    (19, 0),    // DPAD_UP
    (20, 0),    // DPAD_DOWN
    (21, 0),    // DPAD_LEFT
    (22, 0),    // DPAD_RIGHT
];

/// The keys the app asks a device about (`zj.q.H`).
pub const SUPPORTED_KEYS: [i32; 14] = [96, 97, 99, 100, 19, 20, 21, 22, 103, 102, 106, 107, 109, 108];
/// The axes the app reports on (`zj.q.f`): X, Y, Z, RZ, LTRIGGER, RTRIGGER,
/// BRAKE, GAS, HAT_X, HAT_Y.
pub const AXES: [i32; 10] = [0, 1, 11, 14, 17, 18, 23, 22, 15, 16];
/// Of those, what an SDL game controller has (no brake/gas, no hat: SDL
/// reports the d-pad as buttons).
pub const AXES_PRESENT: [i32; 6] = [0, 1, 11, 14, 17, 18];

/// The app's type from the device name.
pub fn kind_of(name: &str) -> i32 {
    let n = name.to_uppercase();
    if n.contains("XBOX") {
        3
    } else if n.contains("DUALSENSE") || n.contains("PS5") {
        2
    } else if n.contains("DUALSHOCK") || n.contains("PS4") || n.contains("PLAYSTATION") {
        1
    } else {
        0
    }
}

/// Stick values inside this are 0, as Android's `MotionRange.getFlat()`.
const FLAT: f32 = 0.08;

fn stick(v: i16) -> f32 {
    let f = (v as f32 / 32767.0).clamp(-1.0, 1.0);
    if f.abs() <= FLAT { 0.0 } else { f }
}

/// One pad's last state, and the events a new state makes.
#[derive(Debug, Default, Clone)]
pub struct State {
    pub buttons: [bool; 15],
    /// left x, left y, right x, right y, left trigger, right trigger.
    pub axes: [f32; 6],
}

impl State {
    /// The events for going from `self` to `new` (the app's grouping: both
    /// left-stick axes as one (x, -y) pair, likewise the right stick).
    pub fn diff(&self, id: i32, new: &State) -> Vec<PadEvent> {
        let mut out = vec![];
        for (i, (&was, &now)) in self.buttons.iter().zip(&new.buttons).enumerate() {
            if was != now {
                let (keycode, scancode) = BUTTONS[i];
                out.push(PadEvent::Button { id, keycode, scancode, down: now });
            }
        }
        let a = &new.axes;
        if self.axes[0..2] != a[0..2] {
            for axis in [0, 1] {
                out.push(PadEvent::Axis { id, axis, x: a[0], y: -a[1], z: 0.0 });
            }
        }
        if self.axes[2..4] != a[2..4] {
            for axis in [11, 14] {
                out.push(PadEvent::Axis { id, axis, x: a[2], y: -a[3], z: 0.0 });
            }
        }
        if self.axes[4] != a[4] {
            out.push(PadEvent::Axis { id, axis: 17, x: 0.0, y: 0.0, z: a[4] });
        }
        if self.axes[5] != a[5] {
            out.push(PadEvent::Axis { id, axis: 18, x: 0.0, y: 0.0, z: a[5] });
        }
        out
    }
}

struct Sdl {
    pump: extern "C" fn(),
    flush: extern "C" fn(u32, u32),
    num_joysticks: extern "C" fn() -> c_int,
    is_controller: extern "C" fn(c_int) -> c_int,
    instance_of_index: extern "C" fn(c_int) -> i32,
    open: extern "C" fn(c_int) -> *mut c_void,
    close: extern "C" fn(*mut c_void),
    name: extern "C" fn(*mut c_void) -> *const c_char,
    attached: extern "C" fn(*mut c_void) -> c_int,
    button: extern "C" fn(*mut c_void, c_int) -> u8,
    axis: extern "C" fn(*mut c_void, c_int) -> i16,
}

fn sdl() -> Option<&'static Sdl> {
    static S: OnceLock<Option<Sdl>> = OnceLock::new();
    S.get_or_init(|| {
        let l = unsafe { libc::dlopen(c"libSDL2-2.0.so.0".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if l.is_null() {
            return None;
        }
        let sym = |n: &CStr| {
            let p = unsafe { libc::dlsym(l, n.as_ptr()) };
            (!p.is_null()).then_some(p)
        };
        macro_rules! f {
            ($n:literal) => {
                unsafe { std::mem::transmute(sym($n)?) }
            };
        }
        let set_hint: extern "C" fn(*const c_char, *const c_char) -> c_int = f!(c"SDL_SetHint");
        // Pads are read while our window has focus; SDL can't tell (no video).
        set_hint(c"SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS".as_ptr(), c"1".as_ptr());
        let init: extern "C" fn(u32) -> c_int = f!(c"SDL_Init");
        const SDL_INIT_GAMECONTROLLER: u32 = 0x2000;
        const SDL_INIT_EVENTS: u32 = 0x4000;
        if init(SDL_INIT_GAMECONTROLLER | SDL_INIT_EVENTS) != 0 {
            return None;
        }
        Some(Sdl {
            pump: f!(c"SDL_PumpEvents"),
            flush: f!(c"SDL_FlushEvents"),
            num_joysticks: f!(c"SDL_NumJoysticks"),
            is_controller: f!(c"SDL_IsGameController"),
            instance_of_index: f!(c"SDL_JoystickGetDeviceInstanceID"),
            open: f!(c"SDL_GameControllerOpen"),
            close: f!(c"SDL_GameControllerClose"),
            name: f!(c"SDL_GameControllerName"),
            attached: f!(c"SDL_GameControllerGetAttached"),
            button: f!(c"SDL_GameControllerGetButton"),
            axis: f!(c"SDL_GameControllerGetAxis"),
        })
    })
    .as_ref()
}

struct Pad {
    instance: i32,
    handle: *mut c_void,
    state: State,
    name: String,
    /// Told to the app (after its first input).
    announced: bool,
}
unsafe impl Send for Pad {}

static PADS: Mutex<Vec<Pad>> = Mutex::new(Vec::new());

/// Android device ids for our pads (any positive int the app hasn't seen).
fn device_id(instance: i32) -> i32 {
    0x1000 + instance
}

/// Read every pad; returns what changed. Cheap when there are none.
pub fn poll() -> Vec<PadEvent> {
    let Some(s) = sdl() else { return vec![] };
    (s.pump)();
    // Nothing reads SDL's queue: drop it so it doesn't fill.
    (s.flush)(0, u32::MAX);
    let mut out = vec![];
    let mut pads = PADS.lock().unwrap();
    pads.retain(|p| {
        if (s.attached)(p.handle) != 0 {
            return true;
        }
        (s.close)(p.handle);
        if p.announced {
            out.push(PadEvent::Disconnected { id: device_id(p.instance) });
        }
        false
    });
    for i in 0..(s.num_joysticks)() {
        let inst = (s.instance_of_index)(i);
        if (s.is_controller)(i) == 0 || pads.iter().any(|p| p.instance == inst) {
            continue;
        }
        let h = (s.open)(i);
        if h.is_null() {
            continue;
        }
        let n = (s.name)(h);
        let name = if n.is_null() { String::new() } else { unsafe { CStr::from_ptr(n) }.to_string_lossy().into_owned() };
        // Until it's used: a receiver with no pad paired (or a device SDL
        // reads as a controller) would switch the app to its controller UI.
        let state = read(s, h);
        pads.push(Pad { instance: inst, handle: h, state, name, announced: false });
    }
    for p in pads.iter_mut() {
        let new = read(s, p.handle);
        let changes = p.state.diff(device_id(p.instance), &new);
        p.state = new;
        if changes.is_empty() {
            continue;
        }
        if !p.announced {
            p.announced = true;
            out.push(PadEvent::Connected { id: device_id(p.instance), kind: kind_of(&p.name), name: p.name.clone() });
        }
        out.extend(changes);
    }
    out
}

/// A controller's buttons and axes now.
fn read(s: &Sdl, h: *mut c_void) -> State {
    let mut st = State::default();
    for (b, slot) in st.buttons.iter_mut().enumerate() {
        *slot = (s.button)(h, b as c_int) != 0;
    }
    // SDL axes: left x/y, right x/y, left/right trigger.
    for (a, slot) in st.axes.iter_mut().enumerate() {
        let v = (s.axis)(h, a as c_int);
        *slot = if a >= 4 { (v.max(0) as f32 / 32767.0).min(1.0) } else { stick(v) };
    }
    st
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_follow_the_app() {
        assert_eq!(kind_of("Xbox Wireless Controller"), 3);
        assert_eq!(kind_of("DualSense Wireless Controller"), 2);
        assert_eq!(kind_of("PS4 Controller"), 1);
        assert_eq!(kind_of("8BitDo Pro 2"), 0);
    }

    #[test]
    fn state_changes_become_the_apps_calls() {
        let mut new = State::default();
        new.buttons[0] = true; // A
        new.axes[1] = 0.5; // left stick down
        new.axes[5] = 1.0; // right trigger
        let ev = State::default().diff(7, &new);
        assert_eq!(ev[0], PadEvent::Button { id: 7, keycode: 96, scancode: 304, down: true });
        assert_eq!(ev[1], PadEvent::Axis { id: 7, axis: 0, x: 0.0, y: -0.5, z: 0.0 });
        assert_eq!(ev[2], PadEvent::Axis { id: 7, axis: 1, x: 0.0, y: -0.5, z: 0.0 });
        assert_eq!(ev[3], PadEvent::Axis { id: 7, axis: 18, x: 0.0, y: 0.0, z: 1.0 });
        assert!(new.diff(7, &new).is_empty());
        assert_eq!(stick(1000), 0.0); // inside the flat zone
    }
}
