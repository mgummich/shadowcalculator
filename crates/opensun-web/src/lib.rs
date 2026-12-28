//! Pure-Rust WebAssembly browser application (`opensun-web`), thin MapLibre GL bridge,
//! interactive solar analysis controls, and `window.__opensun` E2E diagnostics seam.

pub mod app;
pub mod attribution;
pub mod bridge;
pub mod diagnostics;
pub mod map_geojson;
pub mod params;
pub mod verify_scenes;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

#[cfg_attr(target_arch = "wasm32", wasm_bindgen(start))]
pub fn start() -> Result<(), wasm_bindgen::JsValue> {
    app::boot()
}
