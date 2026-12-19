//! Bridge between the immediate-mode UI and async work: one Tokio runtime,
//! and `Remote<T>`, a value that loads in the background and repaints the UI
//! when it arrives.

use parking_lot::Mutex;
use std::future::Future;
use std::sync::{Arc, LazyLock};

pub static RT: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread().enable_all().thread_name("ruvai-rt").build().expect("tokio runtime")
});

pub fn spawn<F>(fut: F)
where
    F: Future<Output = ()> + Send + 'static,
{
    RT.spawn(fut);
}

type Slot<T> = Arc<Mutex<Option<Result<T, String>>>>;

/// A background job whose result the UI picks up later.
pub struct Task<T> {
    slot: Slot<T>,
}

impl<T: Send + 'static> Task<T> {
    pub fn spawn<F>(ctx: &egui::Context, fut: F) -> Self
    where
        F: Future<Output = anyhow::Result<T>> + Send + 'static,
    {
        let slot: Slot<T> = Arc::new(Mutex::new(None));
        let (s, c) = (slot.clone(), ctx.clone());
        RT.spawn(async move {
            let r = fut.await.map_err(|e| format!("{e}{}", tail(&e)));
            *s.lock() = Some(r);
            c.request_repaint();
        });
        Self { slot }
    }

    pub fn take(&mut self) -> Option<Result<T, String>> {
        self.slot.lock().take()
    }
}

/// Keep the first line of an error and, if it's a context chain, its cause.
fn tail(e: &anyhow::Error) -> String {
    let mut chain = e.chain();
    chain.next();
    match chain.next() {
        Some(cause) => format!(" ({cause})"),
        None => String::new(),
    }
}

/// A value loaded from the network.
pub struct Remote<T> {
    pub data: Option<T>,
    pub error: Option<String>,
    task: Option<Task<T>>,
    pub loaded_at: Option<std::time::Instant>,
}

impl<T> Default for Remote<T> {
    fn default() -> Self {
        Self { data: None, error: None, task: None, loaded_at: None }
    }
}

impl<T: Send + 'static> Remote<T> {
    /// Start loading (replacing any load in flight). Old data stays visible.
    pub fn load<F>(&mut self, ctx: &egui::Context, fut: F)
    where
        F: Future<Output = anyhow::Result<T>> + Send + 'static,
    {
        self.error = None;
        self.task = Some(Task::spawn(ctx, fut));
    }

    /// Load once (first time it's shown).
    pub fn ensure<F>(&mut self, ctx: &egui::Context, f: impl FnOnce() -> F)
    where
        F: Future<Output = anyhow::Result<T>> + Send + 'static,
    {
        if self.data.is_none() && self.task.is_none() && self.error.is_none() {
            self.load(ctx, f());
        }
    }

    /// Pick up a finished load. Call every frame before reading `data`.
    pub fn poll(&mut self) -> bool {
        if let Some(t) = &mut self.task {
            if let Some(r) = t.take() {
                self.task = None;
                match r {
                    Ok(v) => {
                        self.data = Some(v);
                        self.loaded_at = Some(std::time::Instant::now());
                    }
                    Err(e) => self.error = Some(e),
                }
                return true;
            }
        }
        false
    }

    pub fn loading(&self) -> bool {
        self.task.is_some()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Older than `secs` (or never loaded)?
    pub fn stale(&self, secs: u64) -> bool {
        self.loaded_at.is_none_or(|t| t.elapsed().as_secs() >= secs)
    }
}
