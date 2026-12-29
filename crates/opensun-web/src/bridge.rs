//! Thin `wasm-bindgen` FFI bindings to `./maplibre-bridge.js` and browser provider transports.

use opensun_analysis::{
    Clock, GpuGridBuffers, GpuGridExecutor, GpuGridRawOutput, OverpassFetchError,
    OverpassRawResponse, OverpassTransport, workgroup_count_1d,
};
use opensun_terrain::{DecodedImage, DemTileFetchError, DemTileTransport};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(raw_module = "./maplibre-bridge.js")]
extern "C" {
    pub fn registerDiagnosticsCallbacks(
        on_collect: &js_sys::Function,
        on_wait_for_paint: &js_sys::Function,
    );
    pub fn getCapturedErrors() -> js_sys::Array;
    pub fn getCapturedRejections() -> js_sys::Array;

    #[allow(clippy::too_many_arguments)]
    pub fn createMap(
        container: &web_sys::Element,
        style_url: &str,
        lon: f64,
        lat: f64,
        zoom: f64,
        height_quality_color_match_json: &str,
        quality_class_color_match_json: &str,
        on_load: &js_sys::Function,
        on_click: &js_sys::Function,
        on_user_move_end: &js_sys::Function,
    ) -> JsValue;

    pub fn setSourceData(map: &JsValue, source_id: &str, geojson_json: &str);
    pub fn setQualityOverlayVisibility(map: &JsValue, visible: bool);
    pub fn setGridOverlayVisibility(map: &JsValue, visible: bool);
    pub fn setSunPathOverlayVisibility(map: &JsValue, visible: bool);
    pub fn setSurfaceSolarLabelsVisibility(map: &JsValue, visible: bool);
    pub fn setSurface3dOverlay(map: &JsValue, visible: bool, vertices_f32: &js_sys::Float32Array);
    pub fn setBasemapStyle(map: &JsValue, style_url: &str);
    pub fn setTerrain3d(map: &JsValue, enabled: bool, pitch_deg: f64);
    pub async fn getShadowSourceData(map: &JsValue) -> JsValue;
    pub async fn getGridSourceData(map: &JsValue) -> JsValue;
    pub fn getCamera(map: &JsValue) -> JsValue;
    pub fn flyToCenter(map: &JsValue, lon: f64, lat: f64, zoom: f64);
    pub fn queryRenderedFeatureCount(map: &JsValue) -> JsValue;
    pub async fn waitForPaint(map: &JsValue, timeout_ms: f64) -> JsValue;
    pub async fn sampleFrames(map: &JsValue, duration_ms: f64) -> JsValue;
    pub async fn fetchTextWithTimeout(
        url: &str,
        method: &str,
        body: Option<&str>,
        timeout_ms: f64,
    ) -> JsValue;
    pub fn canDecodeImages() -> bool;
    pub async fn fetchAndDecodeRgba(url: &str, timeout_ms: f64) -> JsValue;
    pub async fn readFileAsText(file: &web_sys::File) -> JsValue;
    #[allow(clippy::too_many_arguments)]
    pub async fn executeWebGpuSpatialGrid(
        wgsl_source: &str,
        workgroup_count: u32,
        cell_count: u32,
        header_u32: &js_sys::Uint32Array,
        header_f32: &js_sys::Float32Array,
        cells_f32: &js_sys::Float32Array,
        rays_f32: &js_sys::Float32Array,
        prisms_f32: &js_sys::Float32Array,
        rings_u32: &js_sys::Uint32Array,
        verts_f32: &js_sys::Float32Array,
        roof_tris_f32: &js_sys::Float32Array,
        dem_heights_f32: &js_sys::Float32Array,
    ) -> JsValue;
}

pub fn js_bool(obj: &JsValue, key: &str) -> bool {
    js_sys::Reflect::get(obj, &JsValue::from_str(key))
        .ok()
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

pub fn js_f64(obj: &JsValue, key: &str) -> Option<f64> {
    js_sys::Reflect::get(obj, &JsValue::from_str(key))
        .ok()
        .and_then(|v| v.as_f64())
}

pub fn js_string(obj: &JsValue, key: &str) -> Option<String> {
    js_sys::Reflect::get(obj, &JsValue::from_str(key))
        .ok()
        .and_then(|v| v.as_string())
}

pub fn js_u8_vec(obj: &JsValue, key: &str) -> Option<Vec<u8>> {
    let val = js_sys::Reflect::get(obj, &JsValue::from_str(key)).ok()?;
    if val.is_null() || val.is_undefined() {
        return None;
    }
    Some(js_sys::Uint8Array::new(&val).to_vec())
}

pub fn js_f64_vec(obj: &JsValue, key: &str) -> Vec<f64> {
    let Ok(val) = js_sys::Reflect::get(obj, &JsValue::from_str(key)) else {
        return Vec::new();
    };
    if !js_sys::Array::is_array(&val) {
        return Vec::new();
    }
    js_sys::Array::from(&val)
        .iter()
        .filter_map(|x| x.as_f64())
        .collect()
}

pub fn js_string_array(arr: &js_sys::Array) -> Vec<String> {
    arr.iter().filter_map(|v| v.as_string()).collect()
}

/// Monotonic `performance.now()` clock used solely for diagnostic `timingsMs` reporting.
#[derive(Debug, Clone, Copy, Default)]
pub struct PerformanceClock;

impl Clock for PerformanceClock {
    fn now_ms(&self) -> f64 {
        web_sys::window()
            .and_then(|w| w.performance())
            .map(|p| p.now())
            .unwrap_or(0.0)
    }
}

/// Browser `fetch` adapter implementing [`OverpassTransport`].
#[derive(Debug, Clone, Copy, Default)]
pub struct BrowserOverpassTransport;

impl OverpassTransport for BrowserOverpassTransport {
    async fn post_overpass(
        &self,
        endpoint: &str,
        body: &str,
        timeout_ms: u64,
    ) -> Result<OverpassRawResponse, OverpassFetchError> {
        let res = fetchTextWithTimeout(endpoint, "POST", Some(body), timeout_ms as f64).await;
        if js_bool(&res, "ok") {
            let status = js_f64(&res, "status").unwrap_or(0.0) as u16;
            let retry_after = js_string(&res, "retryAfter");
            let text = js_string(&res, "text").unwrap_or_default();
            Ok(OverpassRawResponse {
                status,
                retry_after,
                text,
            })
        } else if js_bool(&res, "timedOut") {
            Err(OverpassFetchError::Timeout)
        } else if js_bool(&res, "bodyReadError") {
            let msg = js_string(&res, "error").unwrap_or_else(|| "body read failed".to_string());
            Err(OverpassFetchError::BodyRead(msg))
        } else {
            let msg = js_string(&res, "error").unwrap_or_else(|| "network error".to_string());
            Err(OverpassFetchError::Network(msg))
        }
    }
}

/// Browser `fetch` + `createImageBitmap` + `OffscreenCanvas` adapter implementing [`DemTileTransport`].
#[derive(Debug, Clone, Copy, Default)]
pub struct BrowserDemTransport;

impl DemTileTransport for BrowserDemTransport {
    async fn fetch_and_decode(
        &self,
        url: &str,
        timeout_ms: u64,
    ) -> Result<DecodedImage, DemTileFetchError> {
        let res = fetchAndDecodeRgba(url, timeout_ms as f64).await;
        if js_bool(&res, "ok") {
            let width = js_f64(&res, "width").unwrap_or(0.0) as u32;
            let height = js_f64(&res, "height").unwrap_or(0.0) as u32;
            let rgba = js_u8_vec(&res, "rgba")
                .ok_or_else(|| DemTileFetchError::Decode("missing RGBA buffer".to_string()))?;
            Ok(DecodedImage {
                width,
                height,
                rgba,
            })
        } else if js_bool(&res, "timedOut") {
            Err(DemTileFetchError::Timeout)
        } else if js_bool(&res, "decodeError") {
            let msg = js_string(&res, "error").unwrap_or_else(|| "image decode error".to_string());
            Err(DemTileFetchError::Decode(msg))
        } else if let Some(err_msg) = js_string(&res, "error") {
            Err(DemTileFetchError::Transport(err_msg))
        } else {
            let status = js_f64(&res, "status").unwrap_or(0.0) as u16;
            if status > 0 {
                let excerpt = js_string(&res, "excerpt").unwrap_or_default();
                Err(DemTileFetchError::Http { status, excerpt })
            } else {
                Err(DemTileFetchError::Transport("network error".to_string()))
            }
        }
    }
}

/// Browser W3C WebGPU (`navigator.gpu`) adapter implementing [`GpuGridExecutor`].
#[derive(Debug, Clone, Copy, Default)]
pub struct BrowserGpuExecutor;

impl GpuGridExecutor for BrowserGpuExecutor {
    async fn execute_grid(
        &self,
        wgsl_source: &str,
        buffers: &GpuGridBuffers,
    ) -> Result<GpuGridRawOutput, String> {
        let wg_count = workgroup_count_1d(buffers.cell_count);
        let h_u32 = js_sys::Uint32Array::from(buffers.header_u32.as_slice());
        let h_f32 = js_sys::Float32Array::from(buffers.header_f32.as_slice());
        let cells = js_sys::Float32Array::from(buffers.cells_binding_f32());
        let rays = js_sys::Float32Array::from(buffers.rays_binding_f32());
        let prisms = js_sys::Float32Array::from(buffers.prisms_binding_f32());
        let rings = js_sys::Uint32Array::from(buffers.rings_binding_u32());
        let verts = js_sys::Float32Array::from(buffers.verts_binding_f32());
        let roof_tris = js_sys::Float32Array::from(buffers.roof_tris_binding_f32());
        let dem = js_sys::Float32Array::from(buffers.dem_heights_binding_f32());

        let res = executeWebGpuSpatialGrid(
            wgsl_source,
            wg_count,
            buffers.cell_count,
            &h_u32,
            &h_f32,
            &cells,
            &rays,
            &prisms,
            &rings,
            &verts,
            &roof_tris,
            &dem,
        )
        .await;

        if !js_bool(&res, "ok") {
            let msg =
                js_string(&res, "error").unwrap_or_else(|| "WebGPU execution failed".to_string());
            return Err(msg);
        }
        let val = js_sys::Reflect::get(&res, &JsValue::from_str("outF32"))
            .map_err(|_| "missing outF32 from WebGPU result".to_string())?;
        if val.is_null() || val.is_undefined() {
            return Err("null outF32 from WebGPU result".to_string());
        }
        let flat = js_sys::Float32Array::new(&val).to_vec();
        GpuGridRawOutput::from_interleaved_vec2(&flat, buffers.cell_count as usize)
            .map_err(|f| f.display_text())
    }
}
