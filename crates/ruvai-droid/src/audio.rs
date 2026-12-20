//! Sound: FMOD's Android output through Java's `AudioTrack`.
//!
//! The engine's FMOD looks for AAudio, then OpenSL ES, then falls back to
//! `org.fmod.AudioDevice`, a small Java wrapper around `AudioTrack`:
//! `init(channels, sampleRate, blockSize, blocks)` opens 16-bit PCM output,
//! `write(bytes, length)` blocks until the samples are queued (which paces
//! FMOD's mixer thread), and `close()` ends it. Here that wrapper is a
//! PulseAudio "simple" stream (PipeWire serves it too), whose write blocks
//! the same way. libpulse-simple is opened at run time, so building
//! doesn't need it.

use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::{Mutex, OnceLock};

use crate::jni::{self, Call, Value};

#[repr(C)]
struct SampleSpec {
    format: u32,
    rate: u32,
    channels: u8,
}

#[repr(C)]
struct ChannelMap {
    channels: u8,
    map: [c_int; 32],
}

#[repr(C)]
struct BufferAttr {
    maxlength: u32,
    tlength: u32,
    prebuf: u32,
    minreq: u32,
    fragsize: u32,
}

const PA_STREAM_PLAYBACK: c_int = 1;
const PA_SAMPLE_S16LE: u32 = 3;

struct Pulse {
    new: extern "C" fn(*const c_char, *const c_char, c_int, *const c_char, *const c_char, *const SampleSpec, *const ChannelMap, *const BufferAttr, *mut c_int) -> *mut c_void,
    write: extern "C" fn(*mut c_void, *const c_void, usize, *mut c_int) -> c_int,
    drain: extern "C" fn(*mut c_void, *mut c_int) -> c_int,
    free: extern "C" fn(*mut c_void),
    strerror: Option<extern "C" fn(c_int) -> *const c_char>,
}

fn sym<T>(lib: *mut c_void, name: &CStr) -> Option<T> {
    let p = unsafe { libc::dlsym(lib, name.as_ptr()) };
    (!p.is_null()).then(|| unsafe { std::mem::transmute_copy(&p) })
}

fn pulse() -> Option<&'static Pulse> {
    static P: OnceLock<Option<Pulse>> = OnceLock::new();
    P.get_or_init(|| {
        let l = unsafe { libc::dlopen(c"libpulse-simple.so.0".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if l.is_null() {
            return None;
        }
        let core = unsafe { libc::dlopen(c"libpulse.so.0".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        Some(Pulse {
            new: sym(l, c"pa_simple_new")?,
            write: sym(l, c"pa_simple_write")?,
            drain: sym(l, c"pa_simple_drain")?,
            free: sym(l, c"pa_simple_free")?,
            strerror: if core.is_null() { None } else { sym(core, c"pa_strerror") },
        })
    })
    .as_ref()
}

fn error_text(p: &Pulse, e: c_int) -> String {
    p.strerror.map(|f| f(e)).filter(|s| !s.is_null()).map(|s| unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned()).unwrap_or_else(|| format!("error {e}"))
}

/// Android's channel order (`CHANNEL_OUT_MONO`, `STEREO`, `5POINT1`,
/// `7POINT1_SURROUND`) as PulseAudio positions.
fn channel_map(channels: u8) -> Option<ChannelMap> {
    const FL: c_int = 1;
    const FR: c_int = 2;
    const FC: c_int = 3;
    const RL: c_int = 5;
    const RR: c_int = 6;
    const LFE: c_int = 7;
    const SL: c_int = 10;
    const SR: c_int = 11;
    let order: &[c_int] = match channels {
        1 => &[0],
        2 => &[FL, FR],
        6 => &[FL, FR, FC, LFE, RL, RR],
        8 => &[FL, FR, FC, LFE, RL, RR, SL, SR],
        _ => return None,
    };
    let mut m = ChannelMap { channels, map: [0; 32] };
    m.map[..order.len()].copy_from_slice(order);
    Some(m)
}

/// The open stream (FMOD uses one `AudioDevice`).
struct Stream(*mut c_void);
unsafe impl Send for Stream {}

static STREAM: Mutex<Option<Stream>> = Mutex::new(None);
/// Bytes a second of the open format, to pace writes once the stream is gone.
static BYTES_PER_SEC: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// `AudioDevice.init(channels, sampleRate, blockSize, blocks)`.
fn open(channels: i64, rate: i64, block: i64, blocks: i64) -> bool {
    let Some(p) = pulse() else {
        eprintln!("[W/ruvai-droid] audio: libpulse-simple.so.0 not found");
        return false;
    };
    let Some(map) = u8::try_from(channels).ok().and_then(channel_map) else { return false };
    let spec = SampleSpec { format: PA_SAMPLE_S16LE, rate: rate as u32, channels: map.channels };
    // AudioTrack's buffer: blockSize * blocks frames, 2 bytes a sample.
    let bytes = (block * blocks * channels * 2).max(1) as u32;
    let attr = BufferAttr { maxlength: u32::MAX, tlength: bytes, prebuf: u32::MAX, minreq: u32::MAX, fragsize: u32::MAX };
    let mut err = 0;
    let s = (p.new)(std::ptr::null(), c"Ruvai".as_ptr(), PA_STREAM_PLAYBACK, std::ptr::null(), c"Roblox".as_ptr(), &spec, &map, &attr, &mut err);
    if s.is_null() {
        eprintln!("[W/ruvai-droid] audio: can't open output: {}", error_text(p, err));
        return false;
    }
    if let Some(old) = STREAM.lock().unwrap().replace(Stream(s)) {
        (p.free)(old.0);
    }
    BYTES_PER_SEC.store((rate * channels * 2).max(0) as u64, std::sync::atomic::Ordering::Relaxed);
    crate::startup::milestone(&format!("audio {channels}ch {rate} Hz"));
    true
}

fn write(data: &[u8]) {
    let (Some(p), Some(s)) = (pulse(), STREAM.lock().unwrap().as_ref().map(|s| s.0)) else { return pace(data.len()) };
    // Write outside the lock: it blocks until there's room.
    let mut err = 0;
    if (p.write)(s, data.as_ptr() as *const c_void, data.len(), &mut err) < 0 {
        // The sound server is gone (e.g. the session ended): drop the stream
        // once rather than failing every block.
        eprintln!("[W/ruvai-droid] audio: write failed: {}; muting", error_text(p, err));
        let mut cur = STREAM.lock().unwrap();
        if cur.as_ref().is_some_and(|c| c.0 == s) {
            cur.take();
            (p.free)(s);
        }
        drop(cur);
        pace(data.len());
    }
}

/// Without a stream, take as long as playing `len` bytes would, so FMOD's
/// mixer thread doesn't spin.
fn pace(len: usize) {
    let rate = BYTES_PER_SEC.load(std::sync::atomic::Ordering::Relaxed);
    let secs = if rate == 0 { 0.01 } else { len as f64 / rate as f64 };
    std::thread::sleep(std::time::Duration::from_secs_f64(secs.min(0.5)));
}

fn close() {
    let (Some(p), Some(s)) = (pulse(), STREAM.lock().unwrap().take()) else { return };
    let mut err = 0;
    (p.drain)(s.0, &mut err);
    (p.free)(s.0);
}

/// Register `org.fmod.AudioDevice` and the `org.fmod.FMOD` queries.
pub fn register() {
    use jni::java::register;
    const DEVICE: &str = "org/fmod/AudioDevice";
    const FMOD: &str = "org/fmod/FMOD";
    register(DEVICE, "<init>", "()V", |_| Value::Void);
    register(DEVICE, "init", "(IIII)Z", |c: &Call| {
        let a = |i: usize| c.args.get(i).map(|v| v.as_i64()).unwrap_or(0);
        Value::Int(open(a(0), a(1), a(2), a(3)) as i64)
    });
    register(DEVICE, "write", "([BI)V", |c: &Call| {
        let len = c.args.get(1).map(|v| v.as_i64()).unwrap_or(0).max(0) as usize;
        if let Some(b) = c.args.first().and_then(|v| jni::prim_bytes(*v)) {
            write(&b[..len.min(b.len())]);
        }
        Value::Void
    });
    register(DEVICE, "close", "()V", |_| {
        close();
        Value::Void
    });
    // The app calls FMOD.init(context) at start.
    register(FMOD, "checkInit", "()Z", |_| Value::Int(1));
    // We provide AudioTrack, not AAudio.
    register(FMOD, "supportsAAudio", "()Z", |_| Value::Int(0));
    register(FMOD, "isBluetoothOn", "()Z", |_| Value::Int(0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_match_pulseaudio() {
        assert_eq!(std::mem::size_of::<SampleSpec>(), 12);
        assert_eq!(std::mem::size_of::<ChannelMap>(), 132);
        assert_eq!(std::mem::size_of::<BufferAttr>(), 20);
        assert_eq!(channel_map(6).unwrap().map[..6], [1, 2, 3, 7, 5, 6]);
        assert!(channel_map(3).is_none());
    }
}
