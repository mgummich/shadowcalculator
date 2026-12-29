//! Pure-Rust WebAssembly browser application (`opensun-web`), thin MapLibre GL bridge,
//! interactive solar analysis controls, and `window.__opensun` E2E diagnostics seam.

pub mod app;
pub mod attribution;
pub mod bridge;
pub mod catalog;
pub mod diagnostics;
pub mod geocoder;
pub mod map_geojson;
pub mod params;
pub mod sun_path_geojson;
pub mod surface_meshes;
pub mod verify_scenes;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

#[cfg_attr(target_arch = "wasm32", wasm_bindgen(start))]
pub fn start() -> Result<(), wasm_bindgen::JsValue> {
    app::boot()
}
