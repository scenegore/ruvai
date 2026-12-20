//! Soft interface sounds: a tick when a game card comes under the pointer,
//! a click for buttons, a chime when a game starts.
//!
//! The sounds are synthesized (no files) and played through PulseAudio's
//! "simple" API (PipeWire serves it too), opened at run time so building
//! doesn't need it. One stream is opened on the first sound and closed again
//! after a moment of quiet, so nothing holds the audio device while idle.

use ruvai_core::settings;
use std::ffi::{c_char, c_int, c_void};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cue {
    /// A game card (or the Play button) comes under the pointer.
    Hover,
    /// A button press.
    Click,
    /// Play: a game is starting.
    Launch,
}

const RATE: u32 = 48_000;

static LAST_LAUNCH: Mutex<Option<Instant>> = Mutex::new(None);

/// Once per frame: a click on anything clickable (the hand cursor) clicks,
/// unless that click just started a game (which has its own sound).
pub fn frame(ctx: &egui::Context) {
    let clicked = ctx.input(|i| i.pointer.any_click());
    if clicked && ctx.output(|o| o.cursor_icon) == egui::CursorIcon::PointingHand {
        let launched = LAST_LAUNCH.lock().unwrap().is_some_and(|t| t.elapsed() < Duration::from_millis(250));
        if !launched {
            play(Cue::Click);
        }
    }
}

/// Queue a sound (if interface sounds are on). Never blocks.
pub fn play(cue: Cue) {
    if cue == Cue::Launch {
        *LAST_LAUNCH.lock().unwrap() = Some(Instant::now());
    }
    if crate::shot::active() {
        return;
    }
    let s = settings::settings();
    if !s.ui_sounds || s.ui_sound_volume <= 0.0 {
        return;
    }
    // Hover ticks: at most one every 45 ms, so a sweep isn't a buzz.
    if cue == Cue::Hover {
        static LAST: Mutex<Option<Instant>> = Mutex::new(None);
        let mut last = LAST.lock().unwrap();
        if last.is_some_and(|t| t.elapsed() < Duration::from_millis(45)) {
            return;
        }
        *last = Some(Instant::now());
    }
    if let Ok(tx) = sender().lock() {
        let _ = tx.send((cue, s.ui_sound_volume.clamp(0.0, 1.0)));
    }
}

fn sender() -> &'static Mutex<Sender<(Cue, f32)>> {
    static TX: OnceLock<Mutex<Sender<(Cue, f32)>>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new().name("ui-sound".into()).spawn(move || player(rx)).ok();
        Mutex::new(tx)
    })
}

/// The samples for a cue (mono, f32, -1..1, before volume).
fn synth(cue: Cue) -> Vec<f32> {
    let sr = RATE as f32;
    let tone = |out: &mut Vec<f32>, start: f32, freq: f32, len: f32, amp: f32, decay: f32| {
        let s0 = (start * sr) as usize;
        let n = (len * sr) as usize;
        if out.len() < s0 + n {
            out.resize(s0 + n, 0.0);
        }
        for i in 0..n {
            let t = i as f32 / sr;
            // 2 ms attack so there's no click, then an exponential fall.
            let env = (t / 0.002).min(1.0) * (-t / decay).exp();
            out[s0 + i] += amp * env * (std::f32::consts::TAU * freq * t).sin();
        }
    };
    let mut v = vec![];
    match cue {
        Cue::Hover => {
            tone(&mut v, 0.0, 2350.0, 0.035, 0.10, 0.008);
            tone(&mut v, 0.0, 1175.0, 0.035, 0.05, 0.010);
        }
        Cue::Click => {
            tone(&mut v, 0.0, 880.0, 0.06, 0.16, 0.014);
            tone(&mut v, 0.012, 1320.0, 0.06, 0.10, 0.014);
        }
        Cue::Launch => {
            // A rising major arpeggio with a soft tail.
            for (k, f) in [523.25, 659.25, 783.99, 1046.5].into_iter().enumerate() {
                tone(&mut v, k as f32 * 0.055, f, 0.5, 0.11, 0.12);
                tone(&mut v, k as f32 * 0.055, f * 2.0, 0.3, 0.03, 0.06);
            }
        }
    }
    v
}

// ── PulseAudio simple ───────────────────────────────────────────────────────

#[repr(C)]
struct SampleSpec {
    format: c_int,
    rate: u32,
    channels: u8,
}

#[repr(C)]
struct BufferAttr {
    maxlength: u32,
    tlength: u32,
    prebuf: u32,
    minreq: u32,
    fragsize: u32,
}

type New = extern "C" fn(*const c_char, *const c_char, c_int, *const c_char, *const c_char, *const SampleSpec, *const c_void, *const BufferAttr, *mut c_int) -> *mut c_void;
type Write = extern "C" fn(*mut c_void, *const c_void, usize, *mut c_int) -> c_int;
type Drain = extern "C" fn(*mut c_void, *mut c_int) -> c_int;
type Free = extern "C" fn(*mut c_void);

struct Pulse {
    new: New,
    write: Write,
    drain: Drain,
    free: Free,
}

fn pulse() -> Option<&'static Pulse> {
    static P: OnceLock<Option<Pulse>> = OnceLock::new();
    P.get_or_init(|| {
        let l = unsafe { libc::dlopen(c"libpulse-simple.so.0".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if l.is_null() {
            tracing::info!("interface sounds: libpulse-simple.so.0 not found");
            return None;
        }
        let sym = |n: &std::ffi::CStr| {
            let p = unsafe { libc::dlsym(l, n.as_ptr()) };
            (!p.is_null()).then_some(p)
        };
        unsafe {
            Some(Pulse {
                new: std::mem::transmute::<*mut c_void, New>(sym(c"pa_simple_new")?),
                write: std::mem::transmute::<*mut c_void, Write>(sym(c"pa_simple_write")?),
                drain: std::mem::transmute::<*mut c_void, Drain>(sym(c"pa_simple_drain")?),
                free: std::mem::transmute::<*mut c_void, Free>(sym(c"pa_simple_free")?),
            })
        }
    })
    .as_ref()
}

fn open(p: &Pulse) -> Option<*mut c_void> {
    const S16LE: c_int = 3;
    const PLAYBACK: c_int = 1;
    let spec = SampleSpec { format: S16LE, rate: RATE, channels: 1 };
    // About 15 ms queued, so a tick sounds right as the pointer arrives.
    let bytes = RATE * 2 * 15 / 1000;
    let attr = BufferAttr { maxlength: u32::MAX, tlength: bytes, prebuf: u32::MAX, minreq: u32::MAX, fragsize: u32::MAX };
    let mut err = 0;
    let s = (p.new)(std::ptr::null(), c"Ruvai".as_ptr(), PLAYBACK, std::ptr::null(), c"Interface sounds".as_ptr(), &spec, std::ptr::null(), &attr, &mut err);
    (!s.is_null()).then_some(s)
}

/// Mixes queued cues into one stream; closes it after 2 s of quiet.
fn player(rx: Receiver<(Cue, f32)>) {
    let Some(p) = pulse() else { return };
    let cache: Vec<(Cue, Vec<f32>)> = [Cue::Hover, Cue::Click, Cue::Launch].into_iter().map(|c| (c, synth(c))).collect();
    let mut stream: Option<*mut c_void> = None;
    // Playing sounds: (cue, gain, next sample).
    let mut voices: Vec<(Cue, f32, usize)> = vec![];
    let block = (RATE / 200) as usize; // 5 ms
    let mut buf = vec![0i16; block];
    let mut quiet_since = Instant::now();
    loop {
        let next = if voices.is_empty() {
            let wait = if stream.is_some() { Duration::from_millis(200) } else { Duration::from_secs(3600) };
            match rx.recv_timeout(wait) {
                Ok(v) => Some(v),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            rx.try_recv().ok()
        };
        if let Some((cue, gain)) = next {
            voices.push((cue, gain, 0));
            while let Ok((cue, gain)) = rx.try_recv() {
                voices.push((cue, gain, 0));
            }
        }
        if voices.is_empty() {
            if let Some(s) = stream {
                if quiet_since.elapsed() > Duration::from_secs(2) {
                    let mut e = 0;
                    (p.drain)(s, &mut e);
                    (p.free)(s);
                    stream = None;
                }
            }
            continue;
        }
        if stream.is_none() {
            stream = open(p);
            if stream.is_none() {
                voices.clear();
                continue;
            }
        }
        for (i, out) in buf.iter_mut().enumerate() {
            let mut acc = 0.0f32;
            for (cue, gain, pos) in &voices {
                let s = &cache.iter().find(|(c, _)| c == cue).unwrap().1;
                if let Some(x) = s.get(pos + i) {
                    acc += x * gain;
                }
            }
            *out = (acc.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        }
        for v in &mut voices {
            v.2 += block;
        }
        voices.retain(|(cue, _, pos)| *pos < cache.iter().find(|(c, _)| c == cue).unwrap().1.len());
        if voices.is_empty() {
            quiet_since = Instant::now();
        }
        let mut e = 0;
        if (p.write)(stream.unwrap(), buf.as_ptr() as *const c_void, buf.len() * 2, &mut e) < 0 {
            (p.free)(stream.take().unwrap());
            voices.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cues_are_short_and_quiet() {
        for c in [Cue::Hover, Cue::Click, Cue::Launch] {
            let s = synth(c);
            assert!(!s.is_empty() && s.len() < RATE as usize, "{c:?} is {} samples", s.len());
            assert!(s.iter().all(|x| x.abs() < 0.6), "{c:?} too loud");
        }
    }
}
