//! Windows-only helpers: multi-instance and window titles.
//!
//! Multi-instance follows the approach documented by MultiAlt (GPLv3): the
//! client refuses to start a second copy while "ROBLOX_singletonMutex" and
//! "ROBLOX_singletonEvent" belong to another client. Ruvai creates both first
//! and keeps them while it runs, so every client starts normally.

use parking_lot::Mutex;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible, SetWindowTextW};

struct Held(Vec<HANDLE>);
unsafe impl Send for Held {}

static HELD: Mutex<Held> = Mutex::new(Held(Vec::new()));

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn enable_multi_instance() -> bool {
    let mut held = HELD.lock();
    if !held.0.is_empty() {
        return true;
    }
    unsafe {
        let m = CreateMutexW(std::ptr::null(), 1, wide("ROBLOX_singletonMutex").as_ptr());
        // A mutex under the event's name makes the client's CreateEvent fail,
        // so it skips single-instance mode instead of closing the other window.
        let e = CreateMutexW(std::ptr::null(), 0, wide("ROBLOX_singletonEvent").as_ptr());
        held.0 = [m, e].into_iter().filter(|h| !h.is_null()).collect();
    }
    held.0.len() == 2
}

pub fn disable_multi_instance() {
    let mut held = HELD.lock();
    for h in held.0.drain(..) {
        unsafe { CloseHandle(h) };
    }
}

struct Search {
    pid: u32,
    found: Vec<HWND>,
}

unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> i32 {
    let s = unsafe { &mut *(lparam as *mut Search) };
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid == s.pid && unsafe { IsWindowVisible(hwnd) } != 0 {
        s.found.push(hwnd);
    }
    1
}

pub fn set_title_for_pid(pid: u32, title: &str) -> bool {
    let mut s = Search { pid, found: vec![] };
    unsafe { EnumWindows(Some(enum_cb), &mut s as *mut Search as LPARAM) };
    let w = wide(title);
    for h in &s.found {
        unsafe { SetWindowTextW(*h, w.as_ptr()) };
    }
    !s.found.is_empty()
}
