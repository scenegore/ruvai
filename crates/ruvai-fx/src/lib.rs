//! Post-processing effects for Vulkan games, as a Vulkan layer.
//!
//! The layer steps in where a game shows a finished picture
//! (`vkQueuePresentKHR`), runs its effects over that picture and shows the
//! result. Everything else goes straight through to the driver.
#![cfg(target_os = "linux")]

pub mod config;
mod depth;
pub mod effects;
mod hud;
pub mod reshade;
mod layer;
mod link;
pub mod overlay;
mod tabs;
pub mod paint;

pub const LAYER_NAME: &str = "VK_LAYER_RUVAI_effects";

/// The manifest the Vulkan loader needs beside the library.
pub fn manifest(library: &std::path::Path) -> String {
    let m = serde_json::json!({
        "file_format_version": "1.2.0",
        "layer": {
            "name": LAYER_NAME,
            "type": "GLOBAL",
            "library_path": library,
            "api_version": "1.4.303",
            "implementation_version": "1",
            "description": "Ruvai's picture effects",
            "functions": { "vkNegotiateLoaderLayerInterfaceVersion": "vkNegotiateLoaderLayerInterfaceVersion" }
        }
    });
    serde_json::to_string_pretty(&m).expect("plain JSON")
}
