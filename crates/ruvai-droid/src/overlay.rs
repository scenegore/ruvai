//! The text you're typing, drawn over the focused TextBox.
//!
//! On a phone the app puts an `EditText` exactly over the box the engine
//! reports (`NativeTextBoxInfo`: position and size in dp, font size, text
//! colour, alignment, padding) and the engine shows the text only once
//! editing ends. Here that field is a small X child window of the game
//! window, drawn with Xft: the text, a caret, and dots for password boxes.
//! libXft is opened at run time.

use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void, CString};
use std::sync::{Mutex, OnceLock};

/// Where and how the box is drawn, from `NativeTextBoxInfo` (dp).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BoxInfo {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub font_size: f32,
    /// `TextXAlignment`: 0 left, 1 right, 2 centre.
    pub x_alignment: i32,
    /// `TextYAlignment`: 0 top, 1 centre, 2 bottom.
    pub y_alignment: i32,
    /// ARGB.
    pub text_color: u32,
    pub padding: [f32; 4],
    pub multiline: bool,
    pub password: bool,
}

/// Android `InputType`: a text or number password variation.
pub fn is_password(input_type: i32) -> bool {
    let class = input_type & 0xf;
    let variation = input_type & 0xff0;
    (class == 1 && matches!(variation, 0x80 | 0x90 | 0xe0)) || (class == 2 && variation == 0x10)
}

type P = *mut c_void;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct RenderColor {
    red: u16,
    green: u16,
    blue: u16,
    alpha: u16,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct XftColor {
    pixel: c_ulong,
    color: RenderColor,
}

#[repr(C)]
struct XftFont {
    ascent: c_int,
    descent: c_int,
    height: c_int,
    max_advance_width: c_int,
}

#[repr(C)]
#[derive(Default)]
struct GlyphInfo {
    width: u16,
    height: u16,
    x: i16,
    y: i16,
    x_off: i16,
    y_off: i16,
}

struct Api {
    create_window: extern "C" fn(P, c_ulong, c_int, c_int, c_uint, c_uint, c_uint, c_ulong, c_ulong) -> c_ulong,
    move_resize: extern "C" fn(P, c_ulong, c_int, c_int, c_uint, c_uint) -> c_int,
    map_raised: extern "C" fn(P, c_ulong) -> c_int,
    unmap: extern "C" fn(P, c_ulong) -> c_int,
    select_input: extern "C" fn(P, c_ulong, std::ffi::c_long) -> c_int,
    flush: extern "C" fn(P) -> c_int,
    default_screen: extern "C" fn(P) -> c_int,
    default_visual: extern "C" fn(P, c_int) -> P,
    default_colormap: extern "C" fn(P, c_int) -> c_ulong,
    font_open_name: extern "C" fn(P, c_int, *const c_char) -> *mut XftFont,
    font_close: extern "C" fn(P, *mut XftFont),
    draw_create: extern "C" fn(P, c_ulong, P, c_ulong) -> P,
    color_alloc: extern "C" fn(P, P, c_ulong, *const RenderColor, *mut XftColor) -> c_int,
    draw_rect: extern "C" fn(P, *const XftColor, c_int, c_int, c_uint, c_uint),
    draw_string: extern "C" fn(P, *const XftColor, *mut XftFont, c_int, c_int, *const u8, c_int),
    extents: extern "C" fn(P, *mut XftFont, *const u8, c_int, *mut GlyphInfo),
}

fn sym<T>(lib: P, name: &str) -> Option<T> {
    let c = CString::new(name).ok()?;
    let p = unsafe { libc::dlsym(lib, c.as_ptr()) };
    (!p.is_null()).then(|| unsafe { std::mem::transmute_copy(&p) })
}

fn api() -> Option<&'static Api> {
    static A: OnceLock<Option<Api>> = OnceLock::new();
    A.get_or_init(|| {
        let open = |n: &std::ffi::CStr| unsafe { libc::dlopen(n.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        let (x, xft) = (open(c"libX11.so.6"), open(c"libXft.so.2"));
        if x.is_null() || xft.is_null() {
            return None;
        }
        Some(Api {
            create_window: sym(x, "XCreateSimpleWindow")?,
            move_resize: sym(x, "XMoveResizeWindow")?,
            map_raised: sym(x, "XMapRaised")?,
            unmap: sym(x, "XUnmapWindow")?,
            select_input: sym(x, "XSelectInput")?,
            flush: sym(x, "XFlush")?,
            default_screen: sym(x, "XDefaultScreen")?,
            default_visual: sym(x, "XDefaultVisual")?,
            default_colormap: sym(x, "XDefaultColormap")?,
            font_open_name: sym(xft, "XftFontOpenName")?,
            font_close: sym(xft, "XftFontClose")?,
            draw_create: sym(xft, "XftDrawCreate")?,
            color_alloc: sym(xft, "XftColorAllocValue")?,
            draw_rect: sym(xft, "XftDrawRect")?,
            draw_string: sym(xft, "XftDrawStringUtf8")?,
            extents: sym(xft, "XftTextExtentsUtf8")?,
        })
    })
    .as_ref()
}

struct State {
    win: c_ulong,
    draw: P,
    font: *mut XftFont,
    font_px: i32,
    /// What's on screen now (box, text, caret, selection).
    shown: Option<(BoxInfo, String, usize, Option<(usize, usize)>)>,
    /// Horizontal scroll, so the caret stays in view.
    scroll: i32,
}
unsafe impl Send for State {}

static STATE: Mutex<Option<State>> = Mutex::new(None);

/// The child window's id, so the window's event loop can spot its exposes.
pub fn window_id() -> Option<c_ulong> {
    STATE.lock().unwrap().as_ref().map(|s| s.win)
}

fn rgba(argb: u32, alpha: u16) -> RenderColor {
    let c = |shift: u32| (((argb >> shift) & 0xff) as u16) * 0x101;
    RenderColor { red: c(16), green: c(8), blue: c(0), alpha }
}

/// Show `text` with the caret at `cursor` (characters) and the selected
/// range highlighted over `info`'s box; `None` hides it. Redraws only on a
/// change, or when `force` (an expose).
pub fn sync(state: Option<(&BoxInfo, &str, usize, Option<(usize, usize)>)>, force: bool) {
    let (Some(a), Some(w)) = (api(), crate::window::window()) else { return };
    let d = crate::window::x_display();
    if d.is_null() {
        return;
    }
    let mut guard = STATE.lock().unwrap();
    let Some((info, text, cursor, selection)) = state else {
        if let Some(s) = guard.as_mut() {
            if s.shown.take().is_some() {
                (a.unmap)(d, s.win);
                (a.flush)(d);
            }
        }
        return;
    };
    let wanted = (info.clone(), text.to_string(), cursor, selection);
    if !force && guard.as_ref().and_then(|s| s.shown.as_ref()) == Some(&wanted) {
        return;
    }
    let scale = crate::startup::DENSITY as f32;
    let (bx, by) = ((info.x * scale) as i32, (info.y * scale) as i32);
    let (bw, bh) = (((info.width * scale) as i32).max(1), ((info.height * scale) as i32).max(1));
    let screen = (a.default_screen)(d);
    let (visual, cmap) = ((a.default_visual)(d, screen), (a.default_colormap)(d, screen));
    let s = guard.get_or_insert_with(|| {
        let win = (a.create_window)(d, w.xwin, bx, by, bw as c_uint, bh as c_uint, 0, 0, 0);
        (a.select_input)(d, win, 1 << 15); // ExposureMask
        State { win, draw: (a.draw_create)(d, win, visual, cmap), font: std::ptr::null_mut(), font_px: 0, shown: None, scroll: 0 }
    });
    let font_px = ((info.font_size * scale).round() as i32).clamp(6, 200);
    if s.font.is_null() || s.font_px != font_px {
        if !s.font.is_null() {
            (a.font_close)(d, s.font);
        }
        let name = CString::new(format!("sans-serif:pixelsize={font_px}")).unwrap();
        s.font = (a.font_open_name)(d, screen, name.as_ptr());
        s.font_px = font_px;
        if s.font.is_null() {
            return;
        }
    }
    let was_shown = s.shown.is_some();
    if s.shown.as_ref().map(|(i, ..)| i) != Some(info) {
        (a.move_resize)(d, s.win, bx, by, bw as c_uint, bh as c_uint);
        s.scroll = 0;
    }
    if !was_shown {
        (a.map_raised)(d, s.win);
    }
    s.shown = Some(wanted);

    // Colours: the box's text colour on a plain background that contrasts.
    let fg = info.text_color;
    let lum = (((fg >> 16) & 0xff) * 3 + ((fg >> 8) & 0xff) * 6 + (fg & 0xff)) / 10;
    let bg = if lum > 128 { 0xff1e1f23 } else { 0xffffffff };
    let alloc = |c: RenderColor| {
        let mut out = XftColor::default();
        (a.color_alloc)(d, visual, cmap, &c, &mut out);
        out
    };
    let (fg_c, bg_c) = (alloc(rgba(fg, 0xffff)), alloc(rgba(bg, 0xffff)));
    // Selection: a solid blue that reads on either background.
    let sel_c = alloc(rgba(if lum > 128 { 0xff264f78 } else { 0xffb3d7ff }, 0xffff));
    (a.draw_rect)(s.draw, &bg_c, 0, 0, bw as c_uint, bh as c_uint);

    let shown: String = if info.password { "•".repeat(text.chars().count()) } else { text.to_string() };
    let font = unsafe { &*s.font };
    let width_of = |t: &str| {
        let mut g = GlyphInfo::default();
        (a.extents)(d, s.font, t.as_ptr(), t.len() as c_int, &mut g);
        g.x_off as i32
    };
    let [pl, pt, pr, pb] = info.padding.map(|p| (p * scale) as i32);
    let inner_w = (bw - pl - pr).max(1);
    let lines: Vec<&str> = if info.multiline { shown.split('\n').collect() } else { vec![shown.as_str()] };
    let line_h = font.ascent + font.descent;
    // The caret's line and column.
    let before: String = shown.chars().take(cursor).collect();
    let caret_line = if info.multiline { before.matches('\n').count() } else { 0 };
    let caret_col_text = before.rsplit('\n').next().unwrap_or("");
    let block_h = line_h * lines.len() as i32;
    let top = match info.y_alignment {
        1 => pt + ((bh - pt - pb) - block_h) / 2,
        2 => bh - pb - block_h,
        _ => pt,
    };
    // Keep the caret in view on one-line boxes.
    let caret_x_text = width_of(caret_col_text);
    if !info.multiline {
        let total = width_of(lines[0]);
        if total <= inner_w {
            s.scroll = 0;
        } else if caret_x_text - s.scroll > inner_w {
            s.scroll = caret_x_text - inner_w;
        } else if caret_x_text < s.scroll {
            s.scroll = caret_x_text;
        }
    }
    let mut caret = (pl, top);
    // Character offset where each line starts (lines are split on '\n').
    let mut line_start = 0usize;
    for (i, line) in lines.iter().enumerate() {
        let lw = width_of(line);
        let left = if info.multiline || lw <= inner_w {
            match info.x_alignment {
                1 => bw - pr - lw,
                2 => pl + (inner_w - lw) / 2,
                _ => pl,
            }
        } else {
            pl - s.scroll
        };
        let base = top + line_h * i as i32 + font.ascent;
        let n = line.chars().count();
        if let Some((sa, sb)) = selection {
            let (a0, b0) = (sa.max(line_start), sb.min(line_start + n));
            if a0 < b0 {
                let x0 = width_of(&line.chars().take(a0 - line_start).collect::<String>());
                let x1 = width_of(&line.chars().take(b0 - line_start).collect::<String>());
                (a.draw_rect)(s.draw, &sel_c, left + x0, top + line_h * i as i32, (x1 - x0).max(1) as c_uint, line_h as c_uint);
            }
        }
        line_start += n + 1;
        (a.draw_string)(s.draw, &fg_c, s.font, left, base, line.as_ptr(), line.len() as c_int);
        if i == caret_line {
            caret = (left + width_of(caret_col_text), top + line_h * i as i32);
        }
    }
    (a.draw_rect)(s.draw, &fg_c, caret.0.clamp(0, bw - 1), caret.1, 1, line_h as c_uint);
    (a.flush)(d);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_input_types() {
        assert!(is_password(0x81)); // TYPE_CLASS_TEXT | TYPE_TEXT_VARIATION_PASSWORD
        assert!(is_password(0xe1)); // web password
        assert!(is_password(0x12)); // number password
        assert!(!is_password(0x1)); // plain text
        assert!(!is_password(0x21)); // email address
    }
}
