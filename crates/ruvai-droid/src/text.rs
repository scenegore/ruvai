//! Text entry into the engine's text boxes.
//!
//! On a phone, when a Roblox `TextBox` gains focus the engine calls
//! `NativeHelper.gameActivity_showKeyboard(textBox, showNativeInput, text,
//! info)`, and the app lays an Android `EditText` (`RbxKeyboard`) over it.
//! That field owns the text: on every change it sends the whole of it back
//! with `NativeGLInterface.nativePassText(textBox, text, enter, cursor)`; on
//! Enter it calls `nativeReturnPressedFromOnScreenKeyboard(textBox)` and,
//! unless the box releases focus itself, `nativePassText(…, true, …)`;
//! Back/Escape calls `nativeReleaseFocus(textBox)`.
//!
//! [`Editor`] plays that field's part for a desktop keyboard: key presses edit
//! the text and cursor here, and the caller sends the result.

/// Android keycodes the editor understands.
pub mod key {
    pub const DPAD_LEFT: i32 = 21;
    pub const DPAD_RIGHT: i32 = 22;
    pub const A: i32 = 29;
    pub const TAB: i32 = 61;
    pub const ENTER: i32 = 66;
    pub const DEL: i32 = 67; // Backspace
    pub const ESCAPE: i32 = 111;
    pub const FORWARD_DEL: i32 = 112;
    pub const MOVE_HOME: i32 = 122;
    pub const MOVE_END: i32 = 123;
    pub const NUMPAD_ENTER: i32 = 160;
}

/// `KeyEvent.META_CTRL_ON`, `META_ALT_ON`, `META_SHIFT_ON`.
const META_CTRL_ON: i32 = 0x1000;
const META_SHIFT_ON: i32 = 0x01;
const META_ALT_ON: i32 = 0x02;

/// What a key press did.
#[derive(Debug, PartialEq, Eq)]
pub enum Edit {
    /// Nothing to tell the engine.
    None,
    /// Text or cursor changed: send `nativePassText(…, false, cursor)`.
    Changed,
    /// Enter on a single-line box: return pressed, then (unless the box
    /// releases focus itself) `nativePassText(…, true, cursor)` and close.
    Return,
    /// Escape: release focus and close.
    Release,
}

/// The focused text box and its text, as the app's `RbxKeyboard` holds it.
#[derive(Debug, Clone)]
pub struct Editor {
    /// The engine's handle for the box (`long textBox`).
    pub text_box: i64,
    text: Vec<char>,
    /// Cursor, in characters.
    cursor: usize,
    /// The other end of the selection (Ctrl+A, Shift+arrows), if any.
    anchor: Option<usize>,
    pub multiline: bool,
    /// `NativeTextBoxInfo.manualFocusRelease`: the box handles Enter itself.
    pub manual_release: bool,
}

impl Editor {
    /// A box just focused with `text`; the cursor goes to the end, as an
    /// `EditText` does when it's filled.
    pub fn new(text_box: i64, text: &str, multiline: bool, manual_release: bool) -> Self {
        let text: Vec<char> = text.chars().collect();
        let cursor = text.len();
        Editor { text_box, text, cursor, anchor: None, multiline, manual_release }
    }

    pub fn text(&self) -> String {
        self.text.iter().collect()
    }

    /// The cursor, in UTF-16 units (Java's `getSelectionStart()`).
    /// The cursor, in characters.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn cursor_utf16(&self) -> i32 {
        self.text[..self.cursor].iter().map(|c| c.len_utf16() as i32).sum()
    }

    /// The selected range (characters), if something is selected.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let a = self.anchor?;
        (a != self.cursor).then(|| (a.min(self.cursor), a.max(self.cursor)))
    }

    /// Delete the selection; true if there was one.
    fn delete_selection(&mut self) -> bool {
        let sel = self.selection();
        self.anchor = None;
        match sel {
            Some((a, b)) => {
                self.text.drain(a..b);
                self.cursor = a;
                true
            }
            None => false,
        }
    }

    /// Move the cursor; with Shift the selection grows from where it was.
    fn move_to(&mut self, to: usize, shift: bool) -> Edit {
        if shift {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = to;
        Edit::Changed
    }

    /// Insert text at the cursor (typing, or a paste), replacing a selection.
    pub fn insert(&mut self, s: &str) -> Edit {
        let s: Vec<char> = s.chars().filter(|c| self.multiline || *c != '\n').filter(|c| *c == '\n' || !c.is_control()).collect();
        if s.is_empty() {
            return Edit::None;
        }
        self.delete_selection();
        let n = s.len();
        self.text.splice(self.cursor..self.cursor, s);
        self.cursor += n;
        Edit::Changed
    }

    /// A key press (`unicode` is the character it types, 0 if none).
    pub fn key(&mut self, keycode: i32, unicode: i32, meta: i32) -> Edit {
        let ctrl = meta & META_CTRL_ON != 0;
        let shift = meta & META_SHIFT_ON != 0;
        let sel = self.selection();
        match keycode {
            key::ENTER | key::NUMPAD_ENTER if self.multiline => self.insert("\n"),
            key::ENTER | key::NUMPAD_ENTER => Edit::Return,
            key::ESCAPE => Edit::Release,
            key::A if ctrl => {
                if self.text.is_empty() {
                    return Edit::None;
                }
                self.anchor = Some(0);
                self.cursor = self.text.len();
                Edit::Changed
            }
            key::DEL | key::FORWARD_DEL if sel.is_some() => {
                self.delete_selection();
                Edit::Changed
            }
            // Without Shift, an arrow collapses a selection to that side.
            key::DPAD_LEFT if !shift && sel.is_some() => self.move_to(sel.unwrap().0, false),
            key::DPAD_RIGHT if !shift && sel.is_some() => self.move_to(sel.unwrap().1, false),
            key::DEL if self.cursor > 0 => {
                let start = if ctrl { self.word_start() } else { self.cursor - 1 };
                self.text.drain(start..self.cursor);
                self.cursor = start;
                Edit::Changed
            }
            key::FORWARD_DEL if self.cursor < self.text.len() => {
                let end = if ctrl { self.word_end() } else { self.cursor + 1 };
                self.text.drain(self.cursor..end);
                Edit::Changed
            }
            key::DPAD_LEFT if self.cursor > 0 => {
                let to = if ctrl { self.word_start() } else { self.cursor - 1 };
                self.move_to(to, shift)
            }
            key::DPAD_RIGHT if self.cursor < self.text.len() => {
                let to = if ctrl { self.word_end() } else { self.cursor + 1 };
                self.move_to(to, shift)
            }
            key::MOVE_HOME if self.cursor > 0 => self.move_to(0, shift),
            key::MOVE_END if self.cursor < self.text.len() => self.move_to(self.text.len(), shift),
            key::TAB => Edit::None,
            _ if unicode > 0 && !ctrl && meta & META_ALT_ON == 0 => match char::from_u32(unicode as u32) {
                Some(c) => self.insert(&c.to_string()),
                None => Edit::None,
            },
            _ => Edit::None,
        }
    }

    /// Start of the word before the cursor (Ctrl+Backspace, Ctrl+Left).
    fn word_start(&self) -> usize {
        let mut i = self.cursor;
        while i > 0 && self.text[i - 1].is_whitespace() {
            i -= 1;
        }
        while i > 0 && !self.text[i - 1].is_whitespace() {
            i -= 1;
        }
        i
    }

    /// End of the word after the cursor (Ctrl+Delete, Ctrl+Right).
    fn word_end(&self) -> usize {
        let mut i = self.cursor;
        let n = self.text.len();
        while i < n && self.text[i].is_whitespace() {
            i += 1;
        }
        while i < n && !self.text[i].is_whitespace() {
            i += 1;
        }
        i
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(e: &mut Editor, s: &str) {
        for c in s.chars() {
            assert_eq!(e.key(0, c as i32, 0), Edit::Changed);
        }
    }

    #[test]
    fn typing_editing_and_cursor() {
        let mut e = Editor::new(7, "ab", false, false);
        assert_eq!(e.cursor_utf16(), 2);
        typed(&mut e, "cd");
        assert_eq!(e.text(), "abcd");
        e.key(key::DPAD_LEFT, 0, 0);
        e.key(key::DPAD_LEFT, 0, 0);
        typed(&mut e, "X");
        assert_eq!((e.text().as_str(), e.cursor_utf16()), ("abXcd", 3));
        e.key(key::DEL, 0, 0);
        e.key(key::FORWARD_DEL, 0, 0);
        assert_eq!(e.text(), "abd");
        e.key(key::MOVE_HOME, 0, 0);
        assert_eq!(e.key(key::DEL, 0, 0), Edit::None);
        e.key(key::MOVE_END, 0, 0);
        assert_eq!(e.cursor_utf16(), 3);
    }

    #[test]
    fn enter_escape_and_shortcuts() {
        let mut e = Editor::new(1, "", false, false);
        assert_eq!(e.key(key::ENTER, 0, 0), Edit::Return);
        assert_eq!(e.key(key::ESCAPE, 0, 0), Edit::Release);
        // Ctrl+A on an empty box does nothing (and types no "a").
        assert_eq!(e.key(key::A, 'a' as i32, META_CTRL_ON), Edit::None);
        let mut m = Editor::new(1, "", true, false);
        assert_eq!(m.key(key::ENTER, 0, 0), Edit::Changed);
        assert_eq!(m.text(), "\n");
    }

    #[test]
    fn word_deletion_and_utf16_cursor() {
        let mut e = Editor::new(1, "hello big world", false, false);
        e.key(key::DEL, 0, META_CTRL_ON);
        assert_eq!(e.text(), "hello big ");
        e.key(key::DPAD_LEFT, 0, META_CTRL_ON);
        assert_eq!(e.cursor_utf16(), 6);
        let mut u = Editor::new(1, "😀", false, false);
        assert_eq!(u.cursor_utf16(), 2);
        assert_eq!(u.insert("a\nb"), Edit::Changed);
        assert_eq!(u.text(), "😀ab");
    }

    #[test]
    fn select_all_and_replace() {
        let mut e = Editor::new(1, "hello world", false, false);
        assert_eq!(e.key(key::A, 'a' as i32, META_CTRL_ON), Edit::Changed);
        assert_eq!(e.selection(), Some((0, 11)));
        typed(&mut e, "x");
        assert_eq!((e.text().as_str(), e.cursor()), ("x", 1));
        // Select all, then Backspace clears.
        e.key(key::A, 'a' as i32, META_CTRL_ON);
        e.key(key::DEL, 0, 0);
        assert_eq!(e.text(), "");
    }

    #[test]
    fn shift_selection() {
        let mut e = Editor::new(1, "abcdef", false, false);
        e.key(key::DPAD_LEFT, 0, META_SHIFT_ON);
        e.key(key::DPAD_LEFT, 0, META_SHIFT_ON);
        assert_eq!(e.selection(), Some((4, 6)));
        assert_eq!(e.insert("Z"), Edit::Changed);
        assert_eq!(e.text(), "abcdZ");
        e.key(key::MOVE_HOME, 0, META_SHIFT_ON);
        assert_eq!(e.selection(), Some((0, 5)));
        // A plain arrow collapses to that side.
        e.key(key::DPAD_RIGHT, 0, 0);
        assert_eq!((e.selection(), e.cursor()), (None, 5));
    }
}
