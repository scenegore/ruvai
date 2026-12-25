//! Ruvai core: accounts, settings, Roblox web API, engines and launching.
//! The UI crate (`ruvai`) only talks to this crate.

pub mod accounts;
pub mod auth;
pub mod backup;
pub mod engine;
pub mod http;
pub mod launch;
pub mod paths;
pub mod settings;
pub mod store;
pub mod vault;

pub use anyhow::{Error, Result};
pub mod api;
pub mod discord;
pub mod events;
pub mod insights;
pub mod instances;
#[cfg(target_os = "linux")]
pub mod overlay;
pub mod playtime;
pub mod regions;
pub mod screenshots;
pub mod warm;
