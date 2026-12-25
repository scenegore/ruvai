//! The shader menu in the game is drawn by a Vulkan layer (ruvai-fx), which
//! never sees a mouse or keyboard: input is offered to it before the game.
//! Each of these answers whether the menu took it.

use std::ffi::{CStr, CString, c_void};
use std::sync::OnceLock;

struct Menu {
    key: extern "C" fn(u32, bool, u32) -> bool,
    text: extern "C" fn(u32) -> bool,
    motion: extern "C" fn(f32, f32, f32, f32, f32, f32, bool) -> bool,
    button: extern "C" fn(u32, bool) -> bool,
    wheel: extern "C" fn(f32, f32) -> bool,
}

fn find(library: &CStr) -> Option<Menu> {
    // Only if the Vulkan loader has it loaded already.
    let l = unsafe { libc::dlopen(library.as_ptr(), libc::RTLD_NOW | libc::RTLD_NOLOAD) };
    if l.is_null() {
        return None;
    }
    let symbol = |name: &CStr| Some(unsafe { libc::dlsym(l, name.as_ptr()) }).filter(|p| !p.is_null());
    // The types are ruvai-fx's own (its src/overlay.rs).
    unsafe {
        Some(Menu {
            key: std::mem::transmute::<*mut c_void, extern "C" fn(u32, bool, u32) -> bool>(symbol(c"ruvai_fx_key")?),
            text: std::mem::transmute::<*mut c_void, extern "C" fn(u32) -> bool>(symbol(c"ruvai_fx_text")?),
            motion: std::mem::transmute::<*mut c_void, extern "C" fn(f32, f32, f32, f32, f32, f32, bool) -> bool>(symbol(c"ruvai_fx_motion")?),
            button: std::mem::transmute::<*mut c_void, extern "C" fn(u32, bool) -> bool>(symbol(c"ruvai_fx_button")?),
            wheel: std::mem::transmute::<*mut c_void, extern "C" fn(f32, f32) -> bool>(symbol(c"ruvai_fx_wheel")?),
        })
    }
}

fn menu() -> Option<&'static Menu> {
    static LIBRARY: OnceLock<Option<CString>> = OnceLock::new();
    static MENU: OnceLock<Menu> = OnceLock::new();
    let library = LIBRARY.get_or_init(|| CString::new(std::env::var("RUVAI_FX_LIBRARY").ok()?).ok()).as_ref()?;
    if MENU.get().is_none() {
        let _ = MENU.set(find(library)?);
    }
    MENU.get()
}

/// `evdev` is the key's code, `state` X's modifiers, `c` the character it
/// stands for.
pub fn key(evdev: u32, down: bool, state: u32, c: Option<char>) -> bool {
    let Some(m) = menu() else { return false };
    // The layer's names for the keys it knows.
    let key = match evdev {
        18 => 'e' as u32,
        1 => 27,
        14 => 8,
        28 | 96 => 13,
        102 => 0x103,
        105 => 0x101,
        106 => 0x102,
        107 => 0x104,
        111 => 127,
        other => 0x10000 + other,
    };
    let mods = state & 1 | u32::from(state & 4 != 0) << 1 | u32::from(state & 8 != 0) << 2;
    let taken = (m.key)(key, down, mods);
    if taken && down && mods & 6 == 0 {
        (m.text)(c.map_or(0, u32::from));
    }
    taken
}

pub fn moved(x: f32, y: f32, size: (i32, i32)) -> bool {
    menu().is_some_and(|m| (m.motion)(x, y, 0.0, 0.0, size.0 as f32, size.1 as f32, false))
}

/// The game holds the pointer in place.
pub fn moved_by(dx: f32, dy: f32, size: (i32, i32)) -> bool {
    menu().is_some_and(|m| (m.motion)(0.0, 0.0, dx, dy, size.0 as f32, size.1 as f32, true))
}

/// X's buttons, of which 4 to 7 are the wheel.
pub fn button(b: u32, down: bool) -> bool {
    let Some(m) = menu() else { return false };
    let wheel = |x, y| down && (m.wheel)(x, y);
    match b {
        4 => wheel(0.0, 1.0),
        5 => wheel(0.0, -1.0),
        6 => wheel(-1.0, 0.0),
        7 => wheel(1.0, 0.0),
        b => (m.button)(b, down),
    }
}
