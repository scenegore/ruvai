//! Small JSON file store with atomic writes and an in-memory cache.

use parking_lot::RwLock;
use serde::{Serialize, de::DeserializeOwned};
use std::path::{Path, PathBuf};

pub struct JsonFile<T> {
    path: fn() -> PathBuf,
    cache: RwLock<Option<T>>,
}

impl<T: Serialize + DeserializeOwned + Default + Clone> JsonFile<T> {
    pub const fn new(path: fn() -> PathBuf) -> Self {
        Self { path, cache: RwLock::new(None) }
    }

    pub fn get(&self) -> T {
        if let Some(v) = self.cache.read().as_ref() {
            return v.clone();
        }
        let value = read_json::<T>(&(self.path)()).unwrap_or_default();
        *self.cache.write() = Some(value.clone());
        value
    }

    /// Change the value in place and save it.
    pub fn update(&self, f: impl FnOnce(&mut T)) -> T {
        let mut v = self.get();
        f(&mut v);
        self.set(v.clone());
        v
    }

    pub fn set(&self, value: T) {
        if let Err(e) = write_json_atomic(&(self.path)(), &value) {
            tracing::warn!("could not save {}: {e}", (self.path)().display());
        }
        *self.cache.write() = Some(value);
    }

    /// Forget the cached copy (after another writer changed the file).
    pub fn reload(&self) {
        *self.cache.write() = None;
    }
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    // Tolerate a UTF-8 BOM from hand-edited files.
    let text = text.trim_start_matches('\u{feff}');
    match serde_json::from_str(text) {
        Ok(v) => Some(v),
        Err(e) => {
            tracing::warn!("{} is unreadable ({e}); using defaults", path.display());
            None
        }
    }
}

pub fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    let data = serde_json::to_vec_pretty(value)?;
    write_atomic(path, &data)
}

pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}
