//! Ruvai's picture effects have a menu in the game. It is drawn by a Vulkan
//! layer (ruvai-fx), which never sees a mouse or keyboard, so input is offered
//! to it before the guest gets it.

use crate::video::{self, event_type as kind};
use std::ffi::{CString, c_void};
use std::sync::OnceLock;

struct Menu {
    key: unsafe extern "C" fn(u32, bool, u32) -> bool,
    text: unsafe extern "C" fn(u32) -> bool,
    motion: unsafe extern "C" fn(f32, f32, f32, f32, f32, f32, bool) -> bool,
    button: unsafe extern "C" fn(u32, bool) -> bool,
    wheel: unsafe extern "C" fn(f32, f32) -> bool,
}

fn find(library: &std::ffi::CStr) -> Option<Menu> {
    // SAFETY: only finds the library if the Vulkan loader has it loaded; the
    // handle is kept, so the functions stay. Their types are ruvai-fx's own.
    unsafe {
        let l = libc::dlopen(library.as_ptr(), libc::RTLD_NOW | libc::RTLD_NOLOAD);
        if l.is_null() {
            return None;
        }
        let symbol = |name: &std::ffi::CStr| {
            let p = libc::dlsym(l, name.as_ptr());
            (!p.is_null()).then_some(p)
        };
        Some(Menu {
            key: std::mem::transmute::<*mut c_void, _>(symbol(c"ruvai_fx_key")?),
            text: std::mem::transmute::<*mut c_void, _>(symbol(c"ruvai_fx_text")?),
            motion: std::mem::transmute::<*mut c_void, _>(symbol(c"ruvai_fx_motion")?),
            button: std::mem::transmute::<*mut c_void, _>(symbol(c"ruvai_fx_button")?),
            wheel: std::mem::transmute::<*mut c_void, _>(symbol(c"ruvai_fx_wheel")?),
        })
    }
}

fn menu() -> Option<&'static Menu> {
    static LIBRARY: OnceLock<Option<CString>> = OnceLock::new();
    static MENU: OnceLock<Menu> = OnceLock::new();
    let library = LIBRARY
        .get_or_init(|| CString::new(std::env::var("RUVAI_FX_LIBRARY").ok()?).ok())
        .as_ref()?;
    if MENU.get().is_none() {
        // Not there until the guest has started Vulkan.
        let _ = MENU.set(find(library)?);
    }
    MENU.get()
}

/// Whether the menu took this event of SDL's, so the guest mustn't get it.
pub(crate) fn takes(raw: &crate::Event) -> bool {
    let word = |at: usize| u32::from_ne_bytes(raw.bytes[at..at + 4].try_into().unwrap());
    let number = |at: usize| f32::from_bits(word(at));
    let which = word(0);
    if !matches!(
        which,
        kind::KEY_DOWN
            | kind::KEY_UP
            | kind::TEXT_INPUT
            | kind::MOUSE_MOTION
            | kind::MOUSE_BUTTON_DOWN
            | kind::MOUSE_BUTTON_UP
            | kind::MOUSE_WHEEL
    ) {
        return false;
    }
    let Some(menu) = menu() else { return false };
    // Offsets into SDL_KeyboardEvent, SDL_MouseMotionEvent,
    // SDL_MouseButtonEvent and SDL_MouseWheelEvent, which start alike with
    // the window at 16.
    // SAFETY: plain values, to functions of the types they were found with.
    unsafe {
        match which {
            kind::KEY_DOWN | kind::KEY_UP => {
                let scancode = word(24);
                // The layer's names for the keys it knows.
                let key = match scancode {
                    8 => 'e' as u32,
                    40 | 88 => 13,
                    41 => 27,
                    42 => 8,
                    74 => 0x103,
                    76 => 127,
                    77 => 0x104,
                    79 => 0x102,
                    80 => 0x101,
                    other => 0x10000 + other,
                };
                let held = u16::from_ne_bytes([raw.bytes[32], raw.bytes[33]]);
                let mods = u32::from(held & 0x3 != 0)
                    | u32::from(held & 0xc0 != 0) << 1
                    | u32::from(held & 0x300 != 0) << 2;
                let down = which == kind::KEY_DOWN;
                let taken = (menu.key)(key, down, mods);
                if taken && down && mods & 6 == 0 {
                    // Letters only: SDL's codes for other keys have bit 30.
                    let c = video::key_from_scancode(scancode, held)
                        .filter(|c| c & (1 << 30) == 0);
                    (menu.text)(c.unwrap_or(0));
                }
                taken
            }
            // The same keys once more, as text.
            kind::TEXT_INPUT => (menu.text)(0),
            kind::MOUSE_MOTION => {
                let window = video::window_from_id(word(16));
                if window.is_null() {
                    return false;
                }
                let (w, h) = video::window_size(window).unwrap_or((0, 0));
                (menu.motion)(
                    number(28),
                    number(32),
                    number(36),
                    number(40),
                    w as f32,
                    h as f32,
                    video::relative_mouse_mode(window),
                )
            }
            kind::MOUSE_WHEEL => (menu.wheel)(number(24), number(28)),
            _ => (menu.button)(u32::from(raw.bytes[24]), which == kind::MOUSE_BUTTON_DOWN),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn everything_goes_to_the_guest_without_the_layer() {
        for which in [0x300u32, 0x301, 0x303, 0x400, 0x401, 0x402, 0x403] {
            let mut e = crate::Event::default();
            e.bytes[..4].copy_from_slice(&which.to_ne_bytes());
            assert!(!super::takes(&e));
        }
    }
}
