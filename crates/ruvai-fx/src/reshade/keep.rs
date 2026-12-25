//! Keeping the chosen preset loaded. Shaders are compiled on a thread of their
//! own while the game goes on with what it had.

use super::preset::Preset;
use super::run::{Chain, Order};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

struct Loading {
    thread: JoinHandle<Result<Chain, String>>,
    stop: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct Keeper {
    pub chain: Option<Chain>,
    loading: Option<Loading>,
    looked: Option<Instant>,
    /// The preset and folder last read, and when the file changed.
    seen: Option<(PathBuf, PathBuf, Option<(SystemTime, u64)>)>,
    preset: Preset,
    /// Replaced ones, until the card is done with them.
    old: Vec<(Chain, u32)>,
}

impl Keeper {
    /// Called once a frame. `order` says what a new chain is made for, and
    /// `report` is where to write how it went.
    pub fn tick(&mut self, preset: &str, folder: &str, report: Option<&Path>, order: impl Fn() -> Order) {
        self.old.iter_mut().for_each(|o| o.1 += 1);
        self.old.retain(|o| o.1 < 240);
        if self.loading.as_ref().is_some_and(|l| l.thread.is_finished()) {
            let l = self.loading.take().unwrap();
            let made = l.thread.join().unwrap_or_else(|_| Err("a shader broke the compiler".into()));
            // Stopped means something newer is wanted.
            if !l.stop.load(Ordering::Relaxed) {
                let said = match made {
                    Ok(mut c) => {
                        c.set_values(&self.preset);
                        crate::layer::say(format_args!("preset ready: {} effects run, {} don't", c.report.running.len(), c.report.failed.len()));
                        for (f, e) in &c.report.failed {
                            crate::layer::say(format_args!("  {f}: {e}"));
                        }
                        let r = c.report.clone();
                        self.retire();
                        self.chain = Some(c).filter(|c| !c.report.running.is_empty());
                        r
                    }
                    Err(e) => {
                        crate::layer::say(format_args!("couldn't load the preset: {e}"));
                        super::run::Report { preset: preset.into(), running: vec![], failed: vec![(String::new(), e)] }
                    }
                };
                if let (Some(p), Ok(text)) = (report, serde_json::to_string_pretty(&said)) {
                    let _ = std::fs::write(p, text);
                }
            }
        }
        if self.looked.is_some_and(|t| t.elapsed() < Duration::from_millis(500)) {
            return;
        }
        self.looked = Some(Instant::now());
        if preset.is_empty() {
            if self.seen.take().is_some() {
                self.stop();
                self.retire();
            }
            return;
        }
        let stamp = std::fs::metadata(preset).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
        let now = (PathBuf::from(preset), PathBuf::from(folder), stamp);
        if self.seen.as_ref() == Some(&now) {
            return;
        }
        let same_place = self.seen.as_ref().is_some_and(|s| s.0 == now.0 && s.1 == now.1);
        let bytes = std::fs::read(preset).unwrap_or_default();
        let read = Preset::parse(&String::from_utf8_lossy(&bytes));
        self.seen = Some(now);
        // Moving a slider needs no compiling.
        let only_values = same_place && self.preset.same_shaders(&read);
        self.preset = read;
        if only_values {
            if let Some(c) = &mut self.chain {
                c.set_values(&self.preset);
            }
            return;
        }
        self.stop();
        let stop = Arc::new(AtomicBool::new(false));
        let mut o = order();
        o.folder = folder.into();
        o.name = preset.into();
        o.preset = self.preset.clone();
        o.stop = stop.clone();
        // Deeply nested expressions need a deep stack.
        match std::thread::Builder::new().name("ruvai-fx".into()).stack_size(64 << 20).spawn(move || Chain::new(o)) {
            Ok(thread) => self.loading = Some(Loading { thread, stop }),
            Err(e) => crate::layer::say(format_args!("couldn't load the preset: {e}")),
        }
    }

    pub fn busy(&self) -> bool {
        self.loading.is_some()
    }

    fn retire(&mut self) {
        if let Some(c) = self.chain.take() {
            self.old.push((c, 0));
        }
    }

    /// Give up on what's being made, and wait until it's gone.
    fn stop(&mut self) {
        if let Some(l) = self.loading.take() {
            l.stop.store(true, Ordering::Relaxed);
            let _ = l.thread.join();
        }
    }
}

/// The card has to be done with everything.
impl Drop for Keeper {
    fn drop(&mut self) {
        self.stop();
    }
}
