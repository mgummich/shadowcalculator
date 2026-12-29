//! Pure-Rust `web-sys` HUD, MapLibre GL synchronization, analysis controls, and `window.__opensun` seam.

use crate::attribution::build_attribution;
use crate::bridge::{
    BrowserDemTransport, BrowserGpuExecutor, BrowserOverpassTransport, PerformanceClock,
    canDecodeImages, createMap, flyToCenter, getCamera, getCapturedErrors, getCapturedRejections,
    getGridSourceData, getShadowSourceData, js_bool, js_f64, js_f64_vec, js_string,
    js_string_array, queryRenderedFeatureCount, readFileAsText, registerDiagnosticsCallbacks,
    sampleFrames, setGridOverlayVisibility, setQualityOverlayVisibility, setSourceData,
    waitForPaint,
};
use crate::diagnostics::{
    CameraDiag, Diagnostics, MapDiag, QualityDiag, SunPositionDiag, build_frame_sample,
    building_quality_summary, compute_sun_position_diag, level_text, occlusion_text,
    source_ref_text, to_sun_position_diag,
};
use crate::map_geojson::{
    QualityClass, ShadowSkippedCount, buildings_quality_to_geojson, buildings_to_geojson,
    empty_feature_collection, height_quality_color, height_quality_color_match_expr,
    height_quality_label, quality_class_color_match_expr, shadows_to_geojson,
    spatial_grid_to_geojson, vegetation_to_geojson,
};
use crate::params::{
    AppState, Center, SurfacePreset, build_permalink_href, fmt_bound, fmt_clean_f64, fmt_date,
    fmt_datetime_local_utc, fmt_time, format_iso8601_utc, parse_datetime_local_utc,
    parse_params_with_fallback, resolve_surface_orientation,
};
use crate::verify_scenes::verify_scene;
use opensun_analysis::{
    AnnualAnalysis, AnnualAnalysisRequest, AnnualSamplingMode, ComputeBackend, LoadedScene,
    PointAnalysis, PointAnalysisRequest, PreparedScene, ProjectedShadowsOptions, SceneLoadOptions,
    SourceKind, SpatialGridAnalysis, SpatialGridAnalysisRequest, analyze_annual, analyze_point,
    analyze_spatial_grid, bbox_around, import_provider_json, load_scene, prepare_scene,
    projected_shadows_from_prepared, projected_shadows_with_options, solar_day_window,
    update_point_analysis_instant,
};
use opensun_data_model::{Failure, HeightMethod, HeightQuality, SceneOrigin};
use opensun_shadow_cpu::{When, utc_day_of_year};
use opensun_solar::{SurfaceOrientation, utc_year_month};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

const STYLE_URL: &str = "https://demotiles.maplibre.org/style.json";
const BUILDINGS_SOURCE_ID: &str = "opensun-buildings";
const VEGETATION_SOURCE_ID: &str = "opensun-vegetation";
const SHADOWS_SOURCE_ID: &str = "opensun-shadows";
const QUALITY_SOURCE_ID: &str = "opensun-quality";
const GRID_SOURCE_ID: &str = "opensun-grid";
const SPATIAL_GRID_DIM: usize = 10;
const SPATIAL_GRID_RADIUS_M: f64 = 60.0;
const PLAYBACK_TICK_MS: i32 = 250;
const PLAYBACK_STEP_MINUTES: f64 = 15.0;
const MONTH_NAMES: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[derive(Debug, Clone, Copy, PartialEq)]
struct AnnualCacheKey {
    scene_version: u64,
    year: i32,
    lon_bits: u64,
    lat_bits: u64,
    surface: Option<SurfaceOrientation>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct PointDayCacheKey {
    scene_version: u64,
    day_start_bits: u64,
    day_end_bits: u64,
    utc_doy: u16,
    lon_bits: u64,
    lat_bits: u64,
    surface: Option<SurfaceOrientation>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct SpatialGridCacheKey {
    scene_version: u64,
    day_start_bits: u64,
    day_end_bits: u64,
    center_lon_bits: u64,
    center_lat_bits: u64,
    surface: Option<SurfaceOrientation>,
}

struct AppModel {
    state: AppState,
    timestamp_ms: f64,
    param_errors: Vec<String>,
    map_handle: JsValue,
    map_loaded: bool,

    observation_point: Option<SceneOrigin>,
    lat_input: String,
    lon_input: String,

    surface_preset: SurfacePreset,
    surface_tilt_deg: f64,
    surface_azimuth_deg: f64,

    loaded_scene: Option<LoadedScene>,
    prepared_scene: Option<PreparedScene>,
    scene_version: u64,
    pushed_scene_version: Option<u64>,
    scene_loading: bool,
    scene_load_error: Option<String>,
    import_error: Option<String>,
    request_generation: u64,

    shadow_geojson_str: String,
    pushed_shadow_key: Option<(u64, i64)>,
    shadow_skipped: Option<ShadowSkippedCount>,
    shadow_failure: Option<String>,
    shadow_limitations: Vec<Failure>,

    point_day_cache_key: Option<PointDayCacheKey>,
    analysis: Option<PointAnalysis>,
    analysis_error: Option<String>,

    annual_open: bool,
    annual_cache_key: Option<AnnualCacheKey>,
    annual_analysis: Option<AnnualAnalysis>,
    annual_error: Option<String>,

    selected_building_id: Option<String>,
    quality_overlay_on: bool,

    spatial_grid_open: bool,
    spatial_grid_loading: bool,
    grid_request_generation: u64,
    spatial_grid_key: Option<SpatialGridCacheKey>,
    spatial_grid: Option<SpatialGridAnalysis>,
    spatial_grid_error: Option<String>,
    spatial_grid_geojson_str: String,
    spatial_grid_version: u64,
    pushed_grid_version: Option<u64>,

    playback_interval_id: Option<i32>,
    playback_tick_closure: Option<Closure<dyn FnMut()>>,
}

struct DomUi {
    doc: web_sys::Document,
    attribution_div: web_sys::Element,
    datetime_input: web_sys::HtmlInputElement,
    slider_label: web_sys::Element,
    slider_input: web_sys::HtmlInputElement,
    play_button: web_sys::HtmlButtonElement,
    share_link: web_sys::HtmlAnchorElement,
    sun_div: web_sys::Element,
    param_errors_container: web_sys::Element,

    load_data_button: web_sys::HtmlButtonElement,
    verify_scene_div: web_sys::Element,
    import_file_input: web_sys::HtmlInputElement,
    import_error_div: web_sys::Element,
    alerts_container: web_sys::Element,

    scene_block: web_sys::Element,
    scene_details_container: web_sys::Element,
    quality_overlay_checkbox: web_sys::HtmlInputElement,
    quality_legend_ul: web_sys::Element,
    toggle_grid_button: web_sys::HtmlButtonElement,
    spatial_grid_container: web_sys::Element,
    building_buttons_wrapper: web_sys::Element,
    building_buttons_row: web_sys::Element,
    quality_inspector_container: web_sys::Element,

    obs_lat_input: web_sys::HtmlInputElement,
    obs_lon_input: web_sys::HtmlInputElement,
    set_point_button: web_sys::HtmlButtonElement,
    surface_preset_select: web_sys::HtmlSelectElement,
    surface_tilt_input: web_sys::HtmlInputElement,
    surface_azimuth_input: web_sys::HtmlInputElement,

    analysis_body_container: web_sys::Element,
    toggle_annual_button: web_sys::HtmlButtonElement,
    annual_container: web_sys::Element,
}

fn el(doc: &web_sys::Document, tag: &str) -> web_sys::Element {
    doc.create_element(tag).expect("create_element")
}

fn append_span(doc: &web_sys::Document, parent: &web_sys::Element, text: &str) {
    let span = el(doc, "span");
    span.set_text_content(Some(text));
    let _ = parent.append_child(&span);
}

fn set_display(element: &web_sys::Element, display: &str) {
    if let Ok(html_el) = element.clone().dyn_into::<web_sys::HtmlElement>() {
        let _ = html_el.style().set_property("display", display);
    }
}

fn prefers_reduced_motion() -> bool {
    web_sys::window()
        .and_then(|w| {
            w.match_media("(prefers-reduced-motion: reduce)")
                .ok()
                .flatten()
        })
        .map(|mql| mql.matches())
        .unwrap_or(false)
}

fn clear_playback_timer(model: &mut AppModel) {
    if let Some(id) = model.playback_interval_id.take()
        && let Some(win) = web_sys::window()
    {
        win.clear_interval_with_handle(id);
    }
}

impl AppModel {
    fn current_surface(&self) -> Option<SurfaceOrientation> {
        resolve_surface_orientation(self.surface_tilt_deg, self.surface_azimuth_deg)
    }

    fn current_sun(&self) -> Option<SunPositionDiag> {
        if let Some(analysis) = &self.analysis {
            return Some(to_sun_position_diag(analysis.visibility.sun));
        }
        let lat = self
            .observation_point
            .map(|p| p.lat)
            .unwrap_or(self.state.center.lat);
        let lon = self
            .observation_point
            .map(|p| p.lon)
            .unwrap_or(self.state.center.lon);
        compute_sun_position_diag(self.timestamp_ms, lat, lon)
    }

    fn recompute_shadows(&mut self) {
        let Some(loaded) = &self.loaded_scene else {
            self.shadow_geojson_str = empty_feature_collection().to_string();
            self.shadow_skipped = None;
            self.shadow_failure = None;
            self.shadow_limitations.clear();
            return;
        };

        let opts = ProjectedShadowsOptions {
            plane_height: None,
            terrain: loaded.terrain.as_ref(),
            at: None,
            drape_on_terrain: loaded.terrain.is_some(),
        };
        let shadow_res = match &self.prepared_scene {
            Some(prepared) => projected_shadows_from_prepared(
                loaded.scene.origin,
                prepared,
                When::Timestamp(self.timestamp_ms),
                opts,
            ),
            None => projected_shadows_with_options(
                &loaded.scene,
                When::Timestamp(self.timestamp_ms),
                opts,
            ),
        };

        match shadow_res {
            Ok(scene_shadows) => {
                self.shadow_failure = None;
                self.shadow_limitations = scene_shadows.limitations.clone();
                if scene_shadows.sun.altitude_rad <= 0.0 {
                    self.shadow_geojson_str = empty_feature_collection().to_string();
                    self.shadow_skipped = None;
                } else {
                    let (fc, skipped) = shadows_to_geojson(loaded.scene.origin, &scene_shadows);
                    self.shadow_geojson_str = fc.to_string();
                    self.shadow_skipped = Some(skipped);
                }
            }
            Err(failure) => {
                self.shadow_geojson_str = empty_feature_collection().to_string();
                self.shadow_skipped = None;
                self.shadow_failure = Some(failure.display_text());
                self.shadow_limitations.clear();
            }
        }
        self.invalidate_spatial_grid_if_stale();
    }

    fn recompute_analysis(&mut self) {
        self.invalidate_spatial_grid_if_stale();
        let (Some(loaded), Some(obs)) = (&self.loaded_scene, self.observation_point) else {
            self.point_day_cache_key = None;
            self.analysis = None;
            self.analysis_error = None;
            self.annual_cache_key = None;
            self.annual_analysis = None;
            self.annual_error = None;
            return;
        };

        let surface = self.current_surface();
        let clock = PerformanceClock;
        let day = solar_day_window(obs.lon, self.timestamp_ms);
        let day_key = PointDayCacheKey {
            scene_version: self.scene_version,
            day_start_bits: day.start.to_bits(),
            day_end_bits: day.end.to_bits(),
            utc_doy: utc_day_of_year(self.timestamp_ms),
            lon_bits: obs.lon.to_bits(),
            lat_bits: obs.lat.to_bits(),
            surface,
        };

        let point_res = match (
            &self.point_day_cache_key,
            &self.analysis,
            &self.prepared_scene,
        ) {
            (Some(prev_key), Some(prev_analysis), Some(prepared)) if *prev_key == day_key => {
                update_point_analysis_instant(
                    prev_analysis,
                    loaded,
                    prepared,
                    obs.lon,
                    obs.lat,
                    self.timestamp_ms,
                    &clock,
                )
            }
            _ => analyze_point(
                &PointAnalysisRequest {
                    loaded,
                    lon: obs.lon,
                    lat: obs.lat,
                    observer_height_metres: None,
                    timestamp: self.timestamp_ms,
                    interval_minutes: None,
                    surface,
                    linke_turbidity: None,
                },
                &clock,
            ),
        };

        match point_res {
            Ok(res) => {
                self.point_day_cache_key = Some(day_key);
                self.analysis = Some(res);
                self.analysis_error = None;
            }
            Err(f) => {
                self.point_day_cache_key = None;
                self.analysis = None;
                self.analysis_error = Some(f.display_text());
            }
        }

        if self.annual_open {
            let (year, _) = utc_year_month(self.timestamp_ms);
            let key = AnnualCacheKey {
                scene_version: self.scene_version,
                year,
                lon_bits: obs.lon.to_bits(),
                lat_bits: obs.lat.to_bits(),
                surface,
            };
            if self.annual_cache_key != Some(key) {
                match analyze_annual(
                    &AnnualAnalysisRequest {
                        loaded,
                        lon: obs.lon,
                        lat: obs.lat,
                        year,
                        observer_height_metres: None,
                        interval_minutes: None,
                        mode: Some(AnnualSamplingMode::MonthlyRepresentative),
                        surface,
                        linke_turbidity: None,
                    },
                    &clock,
                ) {
                    Ok(ann) => {
                        self.annual_analysis = Some(ann);
                        self.annual_error = None;
                        self.annual_cache_key = Some(key);
                    }
                    Err(f) => {
                        self.annual_analysis = None;
                        self.annual_error = Some(f.display_text());
                        self.annual_cache_key = None;
                    }
                }
            }
        } else {
            self.annual_cache_key = None;
            self.annual_analysis = None;
            self.annual_error = None;
        }
    }

    fn current_spatial_grid_key(&self) -> Option<SpatialGridCacheKey> {
        let loaded = self.loaded_scene.as_ref()?;
        let center = self.observation_point.unwrap_or(loaded.scene.origin);
        let bbox = bbox_around(center.lon, center.lat, SPATIAL_GRID_RADIUS_M);
        let center_lon = 0.5 * (bbox.west + bbox.east);
        let day = solar_day_window(center_lon, self.timestamp_ms);
        Some(SpatialGridCacheKey {
            scene_version: self.scene_version,
            day_start_bits: day.start.to_bits(),
            day_end_bits: day.end.to_bits(),
            center_lon_bits: center.lon.to_bits(),
            center_lat_bits: center.lat.to_bits(),
            surface: self.current_surface(),
        })
    }

    fn clear_spatial_grid(&mut self) {
        self.grid_request_generation = self.grid_request_generation.wrapping_add(1);
        self.spatial_grid_key = None;
        self.spatial_grid_open = false;
        self.spatial_grid_loading = false;
        self.spatial_grid = None;
        self.spatial_grid_error = None;
        self.spatial_grid_geojson_str = empty_feature_collection().to_string();
        self.spatial_grid_version = self.spatial_grid_version.wrapping_add(1);
    }

    fn invalidate_spatial_grid_if_stale(&mut self) {
        if !self.spatial_grid_open && self.spatial_grid.is_none() && !self.spatial_grid_loading {
            return;
        }
        if self.current_spatial_grid_key() != self.spatial_grid_key {
            self.clear_spatial_grid();
        }
    }

    fn set_loaded_scene(&mut self, next: LoadedScene) {
        if let Some(sel) = &self.selected_building_id
            && !next.scene.buildings.iter().any(|b| &b.id == sel)
        {
            self.selected_building_id = None;
        }
        self.scene_version = self.scene_version.wrapping_add(1);
        self.prepared_scene = prepare_scene(&next.scene, next.terrain.as_ref()).ok();
        self.point_day_cache_key = None;
        self.loaded_scene = Some(next);
        self.clear_spatial_grid();
        self.recompute_shadows();
        self.recompute_analysis();
    }
}

fn sync_map_and_dom(model_rc: &Rc<RefCell<AppModel>>, ui: &DomUi) {
    // Sync MapLibre sources only when needed, then drop mutable borrow before DOM updates.
    let (map_handle, push_scene_payloads, push_shadows_str, push_grid_str, overlay_on, grid_vis) = {
        let mut m = model_rc.borrow_mut();
        if !m.map_loaded || m.map_handle.is_null() || m.map_handle.is_undefined() {
            (
                JsValue::NULL,
                None,
                None,
                None,
                m.quality_overlay_on,
                m.spatial_grid_open && m.spatial_grid.is_some(),
            )
        } else {
            let scene_payloads = if m.pushed_scene_version != Some(m.scene_version) {
                m.pushed_scene_version = Some(m.scene_version);
                if let Some(ls) = &m.loaded_scene {
                    Some((
                        buildings_to_geojson(&ls.scene.buildings).to_string(),
                        vegetation_to_geojson(&ls.scene.vegetation).to_string(),
                        buildings_quality_to_geojson(&ls.scene.buildings).to_string(),
                    ))
                } else {
                    let empty = empty_feature_collection().to_string();
                    Some((empty.clone(), empty.clone(), empty))
                }
            } else {
                None
            };

            let shadow_key = (m.scene_version, m.timestamp_ms.round() as i64);
            let shadow_payload = if m.pushed_shadow_key != Some(shadow_key) {
                m.pushed_shadow_key = Some(shadow_key);
                Some(m.shadow_geojson_str.clone())
            } else {
                None
            };

            let grid_payload = if m.pushed_grid_version != Some(m.spatial_grid_version) {
                m.pushed_grid_version = Some(m.spatial_grid_version);
                Some(m.spatial_grid_geojson_str.clone())
            } else {
                None
            };

            (
                m.map_handle.clone(),
                scene_payloads,
                shadow_payload,
                grid_payload,
                m.quality_overlay_on,
                m.spatial_grid_open && m.spatial_grid.is_some(),
            )
        }
    };

    if !map_handle.is_null() && !map_handle.is_undefined() {
        if let Some((b_str, v_str, q_str)) = push_scene_payloads {
            setSourceData(&map_handle, BUILDINGS_SOURCE_ID, &b_str);
            setSourceData(&map_handle, VEGETATION_SOURCE_ID, &v_str);
            setSourceData(&map_handle, QUALITY_SOURCE_ID, &q_str);
        }
        if let Some(s_str) = push_shadows_str {
            setSourceData(&map_handle, SHADOWS_SOURCE_ID, &s_str);
        }
        if let Some(g_str) = push_grid_str {
            setSourceData(&map_handle, GRID_SOURCE_ID, &g_str);
        }
        setQualityOverlayVisibility(&map_handle, overlay_on);
        setGridOverlayVisibility(&map_handle, grid_vis);
    }

    let m = model_rc.borrow();
    render_dom(&m, ui);
}

fn render_dom(m: &AppModel, ui: &DomUi) {
    let doc = &ui.doc;

    // 1. Attribution bar
    ui.attribution_div.set_text_content(Some(""));
    let sources_slice = m
        .loaded_scene
        .as_ref()
        .map(|ls| ls.sources.as_slice())
        .unwrap_or(&[]);
    let credits = build_attribution(sources_slice);
    for (i, c) in credits.iter().enumerate() {
        let span = el(doc, "span");
        if i > 0 {
            append_span(doc, &span, " \u{00b7} ");
        }
        let a = el(doc, "a");
        let _ = a.set_attribute("href", &c.href);
        let _ = a.set_attribute("style", "color: #333;");
        a.set_text_content(Some(&c.label));
        let _ = span.append_child(&a);
        let _ = ui.attribution_div.append_child(&span);
    }

    // 2. Time controls, playback button, and permalink
    let dt_val = fmt_datetime_local_utc(m.timestamp_ms);
    if ui.datetime_input.value() != dt_val {
        ui.datetime_input.set_value(&dt_val);
    }

    let solar_lon = m
        .observation_point
        .map(|p| p.lon)
        .unwrap_or(m.state.center.lon);
    let day_window = solar_day_window(solar_lon, m.timestamp_ms);
    let slider_step_ms = m
        .analysis
        .as_ref()
        .map(|a| a.exposure.interval_minutes)
        .unwrap_or(5.0)
        * 60_000.0;

    ui.slider_label.set_text_content(Some(&format!(
        "Time of day (solar day starting {} {} UTC)",
        fmt_date(day_window.start),
        fmt_time(day_window.start)
    )));
    let _ = ui
        .slider_input
        .set_attribute("min", &format!("{}", day_window.start.round() as i64));
    let _ = ui
        .slider_input
        .set_attribute("max", &format!("{}", day_window.end.round() as i64));
    let _ = ui
        .slider_input
        .set_attribute("step", &format!("{}", slider_step_ms.round() as i64));
    let clamped_slider_ms = m.timestamp_ms.clamp(day_window.start, day_window.end);
    let slider_val_str = format!("{}", clamped_slider_ms.round() as i64);
    if ui.slider_input.value() != slider_val_str {
        ui.slider_input.set_value(&slider_val_str);
    }
    let _ = ui
        .slider_input
        .set_attribute("aria-valuetext", &m.state.timestamp_utc);

    let reduced = prefers_reduced_motion();
    let is_playing = m.playback_interval_id.is_some();
    let play_text = if reduced {
        "Step +15 min (reduced motion)"
    } else if is_playing {
        "Pause"
    } else {
        "Play day"
    };
    ui.play_button.set_text_content(Some(play_text));
    let _ = ui
        .play_button
        .set_attribute("aria-pressed", if is_playing { "true" } else { "false" });

    let permalink = build_permalink_href(&m.state);
    let _ = ui.share_link.set_attribute("href", &permalink);

    // 3. Sun readout
    if let Some(sun) = m.current_sun() {
        let mut sun_text = format!(
            "Sun: azimuth {:.2}\u{00b0} \u{00b7} altitude {:.2}\u{00b0}",
            sun.azimuth_deg, sun.altitude_deg
        );
        if sun.altitude_deg <= 0.0 {
            sun_text.push_str(" (below horizon \u{2014} no shadows shown)");
        }
        ui.sun_div.set_text_content(Some(&sun_text));
    }

    // 4. URL param errors
    ui.param_errors_container.set_text_content(Some(""));
    if !m.param_errors.is_empty() {
        let ul = el(doc, "ul");
        let _ = ul.set_attribute("data-testid", "param-errors");
        let _ = ul.set_attribute("style", "margin: 8px 0 0; padding-left: 18px; color: #a00;");
        for err in &m.param_errors {
            let li = el(doc, "li");
            li.set_text_content(Some(err));
            let _ = ul.append_child(&li);
        }
        let _ = ui.param_errors_container.append_child(&ul);
    }

    // 5. Load / Verify scene / File import alerts
    if let Some(scene_id) = &m.state.scene {
        set_display(&ui.load_data_button, "none");
        set_display(&ui.verify_scene_div, "block");
        ui.verify_scene_div.set_text_content(Some(""));
        append_span(doc, &ui.verify_scene_div, "Verify scene: ");
        let strong = el(doc, "strong");
        strong.set_text_content(Some(scene_id));
        let _ = ui.verify_scene_div.append_child(&strong);
        if let Some(vs) = verify_scene(scene_id) {
            append_span(
                doc,
                &ui.verify_scene_div,
                &format!(" \u{2014} {}", vs.description),
            );
        }
    } else {
        set_display(&ui.verify_scene_div, "none");
        set_display(&ui.load_data_button, "inline-block");
        ui.load_data_button.set_disabled(m.scene_loading);
        ui.load_data_button
            .set_text_content(Some(if m.scene_loading {
                "Loading\u{2026}"
            } else {
                "Load data here"
            }));
    }

    if let Some(imp_err) = &m.import_error {
        set_display(&ui.import_error_div, "block");
        ui.import_error_div
            .set_text_content(Some(&format!("Import failed: {imp_err}")));
    } else {
        set_display(&ui.import_error_div, "none");
        ui.import_error_div.set_text_content(Some(""));
    }

    ui.alerts_container.set_text_content(Some(""));
    if let Some(err) = &m.scene_load_error {
        let alert = el(doc, "div");
        let _ = alert.set_attribute("role", "alert");
        let _ = alert.set_attribute("style", "color: #a00; margin-top: 6px;");
        alert.set_text_content(Some(&format!("Data load failed: {err}")));
        let _ = ui.alerts_container.append_child(&alert);
    }
    if let Some(err) = &m.shadow_failure {
        let alert = el(doc, "div");
        let _ = alert.set_attribute("role", "alert");
        let _ = alert.set_attribute("style", "color: #a00; margin-top: 6px;");
        alert.set_text_content(Some(&format!("Shadow computation failed: {err}")));
        let _ = ui.alerts_container.append_child(&alert);
    }
    if !m.shadow_limitations.is_empty() {
        let ul = el(doc, "ul");
        let _ = ul.set_attribute("style", "margin: 6px 0 0; padding-left: 18px; color: #a00;");
        for f in &m.shadow_limitations {
            let li = el(doc, "li");
            li.set_text_content(Some(&f.display_text()));
            let _ = ul.append_child(&li);
        }
        let _ = ui.alerts_container.append_child(&ul);
    }

    // 6. Loaded scene summary, quality overlay, building rows, and quality inspector
    if let Some(ls) = &m.loaded_scene {
        set_display(&ui.scene_block, "block");
        render_scene_details(doc, ls, m, ui);

        ui.quality_overlay_checkbox
            .set_checked(m.quality_overlay_on);
        set_display(
            &ui.quality_legend_ul,
            if m.quality_overlay_on {
                "block"
            } else {
                "none"
            },
        );

        ui.toggle_grid_button.set_disabled(m.spatial_grid_loading);
        let grid_btn_label = if m.spatial_grid_loading {
            "Computing spatial heatmap\u{2026}"
        } else if m.spatial_grid_open {
            "Hide spatial solar heatmap"
        } else {
            "Compute spatial solar heatmap (10\u{00d7}10)"
        };
        ui.toggle_grid_button.set_text_content(Some(grid_btn_label));

        ui.spatial_grid_container.set_text_content(Some(""));
        if m.spatial_grid_open {
            set_display(&ui.spatial_grid_container, "block");
            if let Some(err) = &m.spatial_grid_error {
                let alert = el(doc, "div");
                let _ = alert.set_attribute("role", "alert");
                let _ = alert.set_attribute("style", "color: #a00; margin-top: 4px;");
                alert.set_text_content(Some(&format!("Spatial grid failed: {err}")));
                let _ = ui.spatial_grid_container.append_child(&alert);
            } else if let Some(sg) = &m.spatial_grid {
                render_spatial_grid_panel(doc, sg, &ui.spatial_grid_container);
            }
        } else {
            set_display(&ui.spatial_grid_container, "none");
        }

        ui.building_buttons_row.set_text_content(Some(""));
        if ls.scene.buildings.is_empty() {
            set_display(&ui.building_buttons_wrapper, "none");
        } else {
            set_display(&ui.building_buttons_wrapper, "block");
            for b in &ls.scene.buildings {
                let is_sel = m.selected_building_id.as_deref() == Some(b.id.as_str());
                let btn = el(doc, "button");
                let _ = btn.set_attribute("type", "button");
                let _ = btn.set_attribute("data-building-id", &b.id);
                let _ = btn.set_attribute("data-testid", &format!("building-row-{}", b.id));
                let _ = btn.set_attribute("aria-pressed", if is_sel { "true" } else { "false" });
                let style = if is_sel {
                    "min-height: 28px; padding: 2px 8px; font-weight: 700; border: 2px solid #333; background: #edf2f7; cursor: pointer;"
                } else {
                    "min-height: 28px; padding: 2px 8px; font-weight: 400; border: 1px solid #999; background: #fff; cursor: pointer;"
                };
                let _ = btn.set_attribute("style", style);
                btn.set_text_content(Some(&b.id));

                let _ = ui.building_buttons_row.append_child(&btn);
            }
        }

        ui.quality_inspector_container.set_text_content(Some(""));
        if let Some(sel_id) = &m.selected_building_id
            && let Some(b) = ls.scene.buildings.iter().find(|x| &x.id == sel_id)
        {
            render_building_inspector(doc, b, &ui.quality_inspector_container);
        }
    } else {
        set_display(&ui.scene_block, "none");
    }

    // 7. Surface orientation inputs sync
    if ui.surface_preset_select.value() != m.surface_preset.as_str() {
        ui.surface_preset_select
            .set_value(m.surface_preset.as_str());
    }
    let tilt_str = fmt_clean_f64(m.surface_tilt_deg);
    if ui.surface_tilt_input.value() != tilt_str {
        ui.surface_tilt_input.set_value(&tilt_str);
    }
    let az_str = fmt_clean_f64(m.surface_azimuth_deg);
    if ui.surface_azimuth_input.value() != az_str {
        ui.surface_azimuth_input.set_value(&az_str);
    }

    // 8. Point & annual analysis panel
    render_analysis_panel(doc, m, ui);
}

fn render_scene_details(doc: &web_sys::Document, ls: &LoadedScene, m: &AppModel, ui: &DomUi) {
    let container = &ui.scene_details_container;
    container.set_text_content(Some(""));

    let counts_div = el(doc, "div");
    counts_div.set_text_content(Some(&format!(
        "Buildings: {} \u{00b7} Vegetation: {}",
        ls.building_count, ls.vegetation_count
    )));
    let _ = container.append_child(&counts_div);

    // Height confidence legend (all 6 tiers)
    let legend_wrap = el(doc, "div");
    let _ = legend_wrap.set_attribute("style", "margin-top: 2px;");
    append_span(doc, &legend_wrap, "Height confidence legend:");
    let ul = el(doc, "ul");
    let _ = ul.set_attribute(
        "style",
        "margin: 2px 0 0; padding-left: 0; list-style: none;",
    );
    for q in HeightQuality::ALL {
        let li = el(doc, "li");
        let _ = li.set_attribute(
            "style",
            "display: flex; align-items: center; gap: 6px; margin-top: 2px;",
        );
        let swatch = el(doc, "span");
        let _ = swatch.set_attribute("aria-hidden", "true");
        let _ = swatch.set_attribute(
            "style",
            &format!(
                "display: inline-block; width: 12px; height: 12px; flex-shrink: 0; background: {}; border: 1px solid #0003;",
                height_quality_color(q)
            ),
        );
        let _ = li.append_child(&swatch);
        let count = ls.height_quality.get(q.as_str()).copied().unwrap_or(0);
        append_span(doc, &li, &format!("{}: {count}", height_quality_label(q)));
        let _ = ul.append_child(&li);
    }
    let _ = legend_wrap.append_child(&ul);
    let _ = container.append_child(&legend_wrap);

    // Sources lines
    let sources_wrap = el(doc, "div");
    let _ = sources_wrap.set_attribute("style", "margin-top: 6px;");
    for s in &ls.sources {
        let row = el(doc, "div");
        let line = match &s.detail {
            Some(d) => format!(
                "{}: {} \u{2014} {} ({d})",
                s.kind.as_str(),
                s.label,
                s.status.as_str()
            ),
            None => format!(
                "{}: {} \u{2014} {}",
                s.kind.as_str(),
                s.label,
                s.status.as_str()
            ),
        };
        row.set_text_content(Some(&line));
        let _ = sources_wrap.append_child(&row);
    }
    let _ = container.append_child(&sources_wrap);

    // Skipped shadows notice
    if let Some(skipped) = m.shadow_skipped
        && skipped.total > 0
    {
        let skip_div = el(doc, "div");
        let _ = skip_div.set_attribute("style", "margin-top: 4px; color: #555;");
        let mut reasons = Vec::new();
        if skipped.sun_below_min_altitude > 0 {
            reasons.push(format!("{} sun too low", skipped.sun_below_min_altitude));
        }
        if skipped.at_or_below_plane > 0 {
            reasons.push(format!(
                "{} obstacle at/below ground",
                skipped.at_or_below_plane
            ));
        }
        skip_div.set_text_content(Some(&format!(
            "{} shadow piece(s) not drawn ({})",
            skipped.total,
            reasons.join(", ")
        )));
        let _ = container.append_child(&skip_div);
    }

    // Scene failures
    if !ls.failures.is_empty() {
        let f_ul = el(doc, "ul");
        let _ = f_ul.set_attribute("style", "margin: 6px 0 0; padding-left: 18px; color: #a00;");
        for f in &ls.failures {
            let li = el(doc, "li");
            li.set_text_content(Some(&f.display_text()));
            let _ = f_ul.append_child(&li);
        }
        let _ = container.append_child(&f_ul);
    }

    // Provider diagnostics
    let diag_div = el(doc, "div");
    let _ = diag_div.set_attribute("data-testid", "provider-diagnostics");
    let _ = diag_div.set_attribute("style", "margin-top: 6px; color: #555;");
    append_span(
        doc,
        &diag_div,
        &format!(
            "Candidates: {} \u{00b7} dedup matches: {} ({} cross-ref, {} geometry) \u{00b7} conflicts: {}",
            ls.metrics.candidate_count,
            ls.metrics.dedup_matches,
            ls.metrics.cross_reference_matches,
            ls.metrics.geometry_matches,
            ls.conflict_count
        ),
    );
    let hm_div = el(doc, "div");
    let mut method_parts = Vec::new();
    for hm in HeightMethod::ALL {
        if let Some(&n) = ls.metrics.height_by_method.get(hm.as_str())
            && n > 0
        {
            method_parts.push(format!("{}: {n}", hm.as_str()));
        }
    }
    let hm_summary = if method_parts.is_empty() {
        "none".to_string()
    } else {
        method_parts.join(", ")
    };
    hm_div.set_text_content(Some(&format!("Height method: {hm_summary}")));
    let _ = diag_div.append_child(&hm_div);

    if !ls.rejected_by_provider.is_empty() {
        let rej_div = el(doc, "div");
        let parts: Vec<String> = ls
            .rejected_by_provider
            .iter()
            .map(|(p, n)| format!("{p}: {n}"))
            .collect();
        rej_div.set_text_content(Some(&format!(
            "Rejected malformed features: {}",
            parts.join(", ")
        )));
        let _ = diag_div.append_child(&rej_div);
    }
    let _ = container.append_child(&diag_div);

    // Terrain provenance
    if let Some(tr) = &ls.terrain_ref {
        let t_div = el(doc, "div");
        let _ = t_div.set_attribute("data-testid", "terrain-provenance");
        let _ = t_div.set_attribute("style", "margin-top: 6px; color: #555;");
        append_span(
            doc,
            &t_div,
            &format!(
                "Terrain: {} / {} \u{2014} model ",
                tr.provider, tr.dataset_id
            ),
        );
        let strong = el(doc, "strong");
        strong.set_text_content(Some(tr.model.as_str()));
        let _ = t_div.append_child(&strong);
        let mut suffix = format!(", {} m resolution", fmt_clean_f64(tr.resolution_metres));
        if let Some(vd) = &tr.vertical_datum {
            suffix.push_str(&format!(", vertical datum {vd}"));
        }
        if let Some(ver) = &tr.version {
            suffix.push_str(&format!(", version {ver}"));
        }
        append_span(doc, &t_div, &suffix);

        if let Some(tq) = &ls.terrain_quality {
            let tq_div = el(doc, "div");
            append_span(
                doc,
                &tq_div,
                &format!("Terrain quality: {}", level_text(tq.level)),
            );
            if !tq.assumptions.is_empty() {
                let a_ul = el(doc, "ul");
                let _ = a_ul.set_attribute("style", "margin: 2px 0 0; padding-left: 18px;");
                for a in &tq.assumptions {
                    let li = el(doc, "li");
                    li.set_text_content(Some(a));
                    let _ = a_ul.append_child(&li);
                }
                let _ = tq_div.append_child(&a_ul);
            }
            let _ = t_div.append_child(&tq_div);
        }
        let _ = container.append_child(&t_div);
    }

    // Vegetation quality
    if !ls.scene.vegetation.is_empty() {
        let v_div = el(doc, "div");
        let _ = v_div.set_attribute("data-testid", "vegetation-quality");
        let _ = v_div.set_attribute("style", "margin-top: 6px; color: #555;");
        append_span(doc, &v_div, "Vegetation:");
        let v_ul = el(doc, "ul");
        let _ = v_ul.set_attribute("style", "margin: 2px 0 0; padding-left: 18px;");
        for v in &ls.scene.vegetation {
            let li = el(doc, "li");
            let mut text = format!("{} \u{2014} {}", v.id, v.source.provider);
            if let Some(kind) = v.kind {
                text.push_str(&format!(" ({})", kind.as_str()));
            }
            if let Some(vq) = &v.quality {
                text.push_str(&format!(
                    ": geometry {}, height {}, transmission {}",
                    level_text(vq.geometry.level),
                    level_text(vq.height.level),
                    level_text(vq.transmission.level)
                ));
                if !vq.transmission.assumptions.is_empty() {
                    text.push_str(&format!(
                        " \u{2014} {}",
                        vq.transmission.assumptions.join("; ")
                    ));
                }
            }
            li.set_text_content(Some(&text));
            let _ = v_ul.append_child(&li);
        }
        let _ = v_div.append_child(&v_ul);
        let _ = container.append_child(&v_div);
    }
}

fn render_building_inspector(
    doc: &web_sys::Document,
    b: &opensun_data_model::BuildingObstacle,
    parent: &web_sys::Element,
) {
    let box_div = el(doc, "div");
    let _ = box_div.set_attribute("data-testid", "quality-inspector");
    let _ = box_div.set_attribute(
        "style",
        "margin-top: 6px; padding: 6px; border: 1px solid #ccc; border-radius: 4px;",
    );

    let title = el(doc, "div");
    let _ = title.set_attribute("style", "font-weight: 600;");
    title.set_text_content(Some(&format!("Quality/provenance: {}", b.id)));
    let _ = box_div.append_child(&title);

    let prov_div = el(doc, "div");
    let mut prov_text = format!("Provider: {} #{}", b.source.provider, b.source.source_id);
    if let Some(mf) = &b.merged_from
        && mf.len() > 1
    {
        let merged_str: Vec<String> = mf.iter().map(source_ref_text).collect();
        prov_text.push_str(&format!(" \u{2014} merged from {}", merged_str.join(", ")));
    }
    prov_div.set_text_content(Some(&prov_text));
    let _ = box_div.append_child(&prov_div);

    let fp_div = el(doc, "div");
    let fp_level = b
        .quality
        .as_ref()
        .map(|q| level_text(q.footprint.level))
        .unwrap_or("unknown");
    append_span(doc, &fp_div, &format!("Footprint quality: {fp_level}"));
    if let Some(q) = &b.quality
        && !q.footprint.assumptions.is_empty()
    {
        let ul = el(doc, "ul");
        let _ = ul.set_attribute("style", "margin: 2px 0 0; padding-left: 18px;");
        for a in &q.footprint.assumptions {
            let li = el(doc, "li");
            li.set_text_content(Some(a));
            let _ = ul.append_child(&li);
        }
        let _ = fp_div.append_child(&ul);
    }
    let _ = box_div.append_child(&fp_div);

    let height = b.roof_height - b.base_height;
    let h_div = el(doc, "div");
    let method_str = b.height_method.map(|m| m.as_str()).unwrap_or("unknown");
    let h_level = b
        .quality
        .as_ref()
        .map(|q| level_text(q.height.level))
        .unwrap_or("unknown");
    append_span(
        doc,
        &h_div,
        &format!(
            "Height: {} m \u{2014} method {method_str}, quality {h_level}",
            fmt_clean_f64(height)
        ),
    );
    if let Some(q) = &b.quality
        && !q.height.assumptions.is_empty()
    {
        let ul = el(doc, "ul");
        let _ = ul.set_attribute("style", "margin: 2px 0 0; padding-left: 18px;");
        for a in &q.height.assumptions {
            let li = el(doc, "li");
            li.set_text_content(Some(a));
            let _ = ul.append_child(&li);
        }
        let _ = h_div.append_child(&ul);
    }
    let _ = box_div.append_child(&h_div);

    if let Some(roof) = &b.roof {
        let r_div = el(doc, "div");
        let ridge_part = roof
            .ridge_height
            .map(|rh| format!(", ridge {} m", fmt_clean_f64(rh)))
            .unwrap_or_default();
        r_div.set_text_content(Some(&format!(
            "Roof: {}{ridge_part}, quality {}",
            roof.shape.as_str(),
            level_text(roof.quality.level)
        )));
        let _ = box_div.append_child(&r_div);

        if let Some(rh) = roof.ridge_height
            && rh > b.roof_height
        {
            if roof.faces_3d.is_empty() {
                let lim_div = el(doc, "div");
                let _ = lim_div.set_attribute("data-testid", "roof-flat-prism-limitation");
                let _ = lim_div.set_attribute("style", "margin-top: 2px; color: #a00;");
                lim_div.set_text_content(Some(&format!(
                    "Shadows use the flat prism top ({} m), not the ridge ({} m): the CPU engine extrudes flat prisms, so a pitched roof's ridge is metadata only.",
                    fmt_clean_f64(b.roof_height),
                    fmt_clean_f64(rh)
                )));
                let _ = box_div.append_child(&lim_div);
            } else {
                let mesh_div = el(doc, "div");
                let _ = mesh_div.set_attribute("data-testid", "roof-3d-mesh-status");
                let _ = mesh_div.set_attribute("style", "margin-top: 2px; color: #2f855a;");
                mesh_div.set_text_content(Some(&format!(
                    "3D LoD2 roof mesh active ({} surface(s), eaves {} m, ridge {} m): shadows and rays intersect surveyed 3D roof geometry.",
                    roof.faces_3d.len(),
                    fmt_clean_f64(b.roof_height),
                    fmt_clean_f64(rh)
                )));
                let _ = box_div.append_child(&mesh_div);
            }
        }
    }

    if let Some(conflicts) = &b.conflicts
        && !conflicts.is_empty()
    {
        let c_div = el(doc, "div");
        let _ = c_div.set_attribute("role", "alert");
        let _ = c_div.set_attribute("data-testid", "quality-conflict-warning");
        let _ = c_div.set_attribute("style", "margin-top: 4px; color: #a00;");
        append_span(doc, &c_div, "Provider conflict:");
        let ul = el(doc, "ul");
        let _ = ul.set_attribute("style", "margin: 2px 0 0; padding-left: 18px;");
        for c in conflicts {
            let li = el(doc, "li");
            let alts: Vec<String> = c
                .alternatives
                .iter()
                .map(|a| source_ref_text(&a.source))
                .collect();
            li.set_text_content(Some(&format!(
                "{}: kept {} over {} \u{2014} {}",
                c.field.as_str(),
                source_ref_text(&c.selected),
                alts.join(", "),
                c.reason
            )));
            let _ = ul.append_child(&li);
        }
        let _ = c_div.append_child(&ul);
        let _ = box_div.append_child(&c_div);
    }

    let _ = parent.append_child(&box_div);
}

fn render_analysis_panel(doc: &web_sys::Document, m: &AppModel, ui: &DomUi) {
    let body = &ui.analysis_body_container;
    body.set_text_content(Some(""));

    if m.observation_point.is_none() {
        let d = el(doc, "div");
        d.set_text_content(Some("No observation point set."));
        let _ = body.append_child(&d);
    } else if m.loaded_scene.is_none() {
        let d = el(doc, "div");
        d.set_text_content(Some(
            "Observation point set. Load data (or pick a `?scene=` verify scene) to analyse it.",
        ));
        let _ = body.append_child(&d);
    }

    if let Some(err) = &m.analysis_error {
        let alert = el(doc, "div");
        let _ = alert.set_attribute("role", "alert");
        let _ = alert.set_attribute("style", "color: #a00;");
        alert.set_text_content(Some(&format!("Analysis failed: {err}")));
        let _ = body.append_child(&alert);
    }

    if let Some(analysis) = &m.analysis {
        let wrap = el(doc, "div");
        let add_line = |text: &str, bold: bool| {
            let line = el(doc, "div");
            if bold {
                let _ = line.set_attribute("style", "font-weight: 600;");
            }
            line.set_text_content(Some(text));
            let _ = wrap.append_child(&line);
        };

        add_line(
            if analysis.exposure.sunny_now {
                "\u{2600}\u{fe0f} Sunny now"
            } else {
                "\u{2601}\u{fe0f} Shaded now"
            },
            true,
        );
        add_line(
            &format!(
                "Blocking: {}",
                occlusion_text(&analysis.visibility.occlusion, m.loaded_scene.as_ref())
            ),
            false,
        );
        add_line(
            &format!(
                "Direct beam irradiance now: {:.1} W/m\u{00b2} (clear-sky DNI {:.1} W/m\u{00b2})",
                analysis.visibility.direct_irradiance_wm2, analysis.visibility.dni_wm2
            ),
            false,
        );
        add_line(
            &format!(
                "Global tilted irradiance (GTI) now: {:.1} W/m\u{00b2} (diffuse {:.1} + reflected {:.1} W/m\u{00b2})",
                analysis.visibility.gti_wm2,
                analysis.visibility.diffuse_irradiance_wm2,
                analysis.visibility.reflected_irradiance_wm2
            ),
            false,
        );
        add_line(
            &format!(
                "Sky view factor (SVF): {:.2} horizontal \u{00b7} {:.2} surface",
                analysis.exposure.sky_view_factor, analysis.exposure.surface_sky_view_factor
            ),
            false,
        );
        add_line(
            &format!(
                "Today's total direct sun: {:.2} h",
                analysis.exposure.direct_sun_hours
            ),
            false,
        );
        let wh = analysis.exposure.direct_irradiation_wh_per_m2;
        add_line(
            &format!(
                "Today's clear-sky direct irradiation: {:.2} kWh/m\u{00b2} ({} Wh/m\u{00b2})",
                wh / 1000.0,
                wh.round() as i64
            ),
            false,
        );
        add_line(
            &format!(
                "Today's global tilted irradiation: {:.2} kWh/m\u{00b2} \u{00b7} PV yield: {:.2} kWh/kWp",
                analysis.exposure.global_irradiation_wh_per_m2 / 1000.0,
                analysis.exposure.specific_pv_yield_kwh_per_kwp
            ),
            false,
        );

        let intervals_str = if analysis.exposure.sunny_intervals.is_empty() {
            "none".to_string()
        } else {
            let ws = analysis.exposure.window.start;
            analysis
                .exposure
                .sunny_intervals
                .iter()
                .map(|iv| {
                    format!(
                        "{}\u{2013}{}",
                        fmt_bound(iv.start, ws),
                        fmt_bound(iv.end, ws)
                    )
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        add_line(&format!("Sunny intervals today: {intervals_str}"), false);

        let ws = analysis.exposure.window.start;
        if let Some(next_sun) = analysis.exposure.next_sun_transition {
            add_line(&format!("Next sun: {}", fmt_bound(next_sun, ws)), false);
        }
        if let Some(next_shade) = analysis.exposure.next_shade_transition {
            add_line(&format!("Next shade: {}", fmt_bound(next_shade, ws)), false);
        }
        add_line(
            &format!(
                "Sampling interval: {} min",
                fmt_clean_f64(analysis.exposure.interval_minutes)
            ),
            false,
        );
        add_line(
            &format!(
                "Observer height: {} m",
                fmt_clean_f64(analysis.observer_height_metres)
            ),
            false,
        );

        if !analysis.failures.is_empty() {
            let ul = el(doc, "ul");
            let _ = ul.set_attribute("style", "margin: 6px 0 0; padding-left: 18px; color: #a00;");
            for f in &analysis.failures {
                let li = el(doc, "li");
                li.set_text_content(Some(&f.display_text()));
                let _ = ul.append_child(&li);
            }
            let _ = wrap.append_child(&ul);
        }

        let _ = body.append_child(&wrap);

        set_display(&ui.toggle_annual_button, "inline-block");
        ui.toggle_annual_button
            .set_text_content(Some(if m.annual_open {
                "Hide annual solar summary"
            } else {
                "Show annual solar summary"
            }));

        ui.annual_container.set_text_content(Some(""));
        if m.annual_open {
            set_display(&ui.annual_container, "block");
            if let Some(err) = &m.annual_error {
                let alert = el(doc, "div");
                let _ = alert.set_attribute("role", "alert");
                let _ = alert.set_attribute("style", "color: #a00; margin-top: 6px;");
                alert.set_text_content(Some(&format!("Annual analysis failed: {err}")));
                let _ = ui.annual_container.append_child(&alert);
            } else if let Some(ann) = &m.annual_analysis {
                render_annual_summary(doc, ann, &ui.annual_container);
            }
        } else {
            set_display(&ui.annual_container, "none");
        }
    } else {
        set_display(&ui.toggle_annual_button, "none");
        set_display(&ui.annual_container, "none");
        ui.annual_container.set_text_content(Some(""));
    }
}

fn render_annual_summary(doc: &web_sys::Document, ann: &AnnualAnalysis, parent: &web_sys::Element) {
    let panel = el(doc, "div");
    let _ = panel.set_attribute("data-testid", "annual-panel");
    let _ = panel.set_attribute(
        "style",
        "margin-top: 8px; padding: 6px; border: 1px solid #cbd5e0; border-radius: 4px; background: #f7fafc;",
    );

    let add_line = |text: &str, bold: bool| {
        let d = el(doc, "div");
        if bold {
            let _ = d.set_attribute("style", "font-weight: 600;");
        }
        d.set_text_content(Some(text));
        let _ = panel.append_child(&d);
    };

    add_line(&format!("Annual solar summary ({})", ann.annual.year), true);
    add_line(
        &format!(
            "Annual direct sun: {:.1} h",
            ann.annual.annual_direct_sun_hours
        ),
        false,
    );
    add_line(
        &format!(
            "Annual clear-sky direct irradiation: {:.1} kWh/m\u{00b2}",
            ann.annual.annual_direct_irradiation_kwh_per_m2
        ),
        false,
    );
    add_line(
        &format!(
            "Annual global tilted irradiation (GTI): {:.1} kWh/m\u{00b2}",
            ann.annual.annual_global_irradiation_kwh_per_m2
        ),
        false,
    );
    add_line(
        &format!(
            "Annual PV specific yield (PVWatts 14% loss): {:.0} kWh/kWp",
            ann.annual.annual_specific_pv_yield_kwh_per_kwp
        ),
        false,
    );

    let cd_title = el(doc, "div");
    let _ = cd_title.set_attribute("style", "margin-top: 6px; font-weight: 600;");
    cd_title.set_text_content(Some("Cardinal solstices & equinoxes:"));
    let _ = panel.append_child(&cd_title);

    let cd = &ann.annual.cardinal_days;
    let cd_ul = el(doc, "ul");
    let _ = cd_ul.set_attribute("style", "margin: 2px 0 0; padding-left: 18px;");
    for (label, summary) in [
        ("Spring equinox", &cd.spring_equinox),
        ("Summer solstice", &cd.summer_solstice),
        ("Autumn equinox", &cd.autumn_equinox),
        ("Winter solstice", &cd.winter_solstice),
    ] {
        let li = el(doc, "li");
        li.set_text_content(Some(&format!(
            "{label} ({}): {:.2} h \u{00b7} {:.2} kWh/m\u{00b2}",
            summary.date_utc,
            summary.direct_sun_hours,
            summary.direct_irradiation_wh_per_m2 / 1000.0
        )));
        let _ = cd_ul.append_child(&li);
    }
    let _ = panel.append_child(&cd_ul);

    let mo_title = el(doc, "div");
    let _ = mo_title.set_attribute("style", "margin-top: 6px; font-weight: 600;");
    mo_title.set_text_content(Some("Monthly breakdown:"));
    let _ = panel.append_child(&mo_title);

    let mo_ul = el(doc, "ul");
    let _ = mo_ul.set_attribute("style", "margin: 2px 0 0; padding-left: 18px;");
    for mo in &ann.annual.months {
        let name = MONTH_NAMES
            .get(usize::from(mo.month.saturating_sub(1)))
            .copied()
            .unwrap_or("Month");
        let li = el(doc, "li");
        li.set_text_content(Some(&format!(
            "{name}: {:.1} h ({:.2} h/d) \u{00b7} {:.1} kWh/m\u{00b2}",
            mo.total_direct_sun_hours,
            mo.mean_daily_direct_sun_hours,
            mo.total_irradiation_kwh_per_m2
        )));
        let _ = mo_ul.append_child(&li);
    }
    let _ = panel.append_child(&mo_ul);

    if !ann.annual.limitations.is_empty() {
        let lim_ul = el(doc, "ul");
        let _ = lim_ul.set_attribute(
            "style",
            "margin: 6px 0 0; padding-left: 18px; color: #555; font-size: 12px;",
        );
        for f in &ann.annual.limitations {
            let li = el(doc, "li");
            li.set_text_content(Some(&f.display_text()));
            let _ = lim_ul.append_child(&li);
        }
        let _ = panel.append_child(&lim_ul);
    }

    let _ = parent.append_child(&panel);
}

fn render_spatial_grid_panel(
    doc: &web_sys::Document,
    sg: &SpatialGridAnalysis,
    parent: &web_sys::Element,
) {
    let box_div = el(doc, "div");
    let _ = box_div.set_attribute("data-testid", "spatial-grid-panel");
    let _ = box_div.set_attribute(
        "style",
        "margin-top: 6px; padding: 6px; border: 1px solid #cbd5e0; border-radius: 4px; background: #f7fafc;",
    );
    let add_line = |text: &str, bold: bool| {
        let d = el(doc, "div");
        if bold {
            let _ = d.set_attribute("style", "font-weight: 600;");
        }
        d.set_text_content(Some(text));
        let _ = box_div.append_child(&d);
    };

    add_line(
        &format!(
            "Spatial solar heatmap ({}\u{00d7}{} cells, label + colour)",
            sg.grid.cols, sg.grid.rows
        ),
        true,
    );
    add_line(
        &format!(
            "Direct sun hours: min {:.1} h \u{00b7} mean {:.1} h \u{00b7} max {:.1} h",
            sg.grid.min_direct_sun_hours,
            sg.grid.mean_direct_sun_hours,
            sg.grid.max_direct_sun_hours
        ),
        false,
    );
    add_line(
        &format!(
            "Global irradiation (GTI): {:.2}\u{2013}{:.2} kWh/m\u{00b2}",
            sg.grid.min_global_irradiation_wh_per_m2 / 1000.0,
            sg.grid.max_global_irradiation_wh_per_m2 / 1000.0
        ),
        false,
    );
    let backend_text = match sg.backend {
        ComputeBackend::WebGpu => "webgpu (CPU-parity verified)".to_string(),
        ComputeBackend::Cpu => match &sg.gpu_fallback_reason {
            Some(reason) => format!("cpu ({reason})"),
            None => "cpu".to_string(),
        },
    };
    add_line(&format!("Compute backend: {backend_text}"), false);

    let _ = parent.append_child(&box_div);
}

fn clone_dom_ui(ui: &DomUi) -> DomUi {
    DomUi {
        doc: ui.doc.clone(),
        attribution_div: ui.attribution_div.clone(),
        datetime_input: ui.datetime_input.clone(),
        slider_label: ui.slider_label.clone(),
        slider_input: ui.slider_input.clone(),
        play_button: ui.play_button.clone(),
        share_link: ui.share_link.clone(),
        sun_div: ui.sun_div.clone(),
        param_errors_container: ui.param_errors_container.clone(),
        load_data_button: ui.load_data_button.clone(),
        verify_scene_div: ui.verify_scene_div.clone(),
        import_file_input: ui.import_file_input.clone(),
        import_error_div: ui.import_error_div.clone(),
        alerts_container: ui.alerts_container.clone(),
        scene_block: ui.scene_block.clone(),
        scene_details_container: ui.scene_details_container.clone(),
        quality_overlay_checkbox: ui.quality_overlay_checkbox.clone(),
        quality_legend_ul: ui.quality_legend_ul.clone(),
        toggle_grid_button: ui.toggle_grid_button.clone(),
        spatial_grid_container: ui.spatial_grid_container.clone(),
        building_buttons_wrapper: ui.building_buttons_wrapper.clone(),
        building_buttons_row: ui.building_buttons_row.clone(),
        quality_inspector_container: ui.quality_inspector_container.clone(),
        obs_lat_input: ui.obs_lat_input.clone(),
        obs_lon_input: ui.obs_lon_input.clone(),
        set_point_button: ui.set_point_button.clone(),
        surface_preset_select: ui.surface_preset_select.clone(),
        surface_tilt_input: ui.surface_tilt_input.clone(),
        surface_azimuth_input: ui.surface_azimuth_input.clone(),
        analysis_body_container: ui.analysis_body_container.clone(),
        toggle_annual_button: ui.toggle_annual_button.clone(),
        annual_container: ui.annual_container.clone(),
    }
}

fn build_dom_skeleton(
    doc: &web_sys::Document,
    root: &web_sys::Element,
) -> (web_sys::Element, DomUi) {
    root.set_text_content(Some(""));

    let map_container = el(doc, "div");
    let _ = map_container.set_attribute("style", "position: fixed; inset: 0;");
    let _ = root.append_child(&map_container);

    let attribution_div = el(doc, "div");
    let _ = attribution_div.set_attribute("data-testid", "attribution");
    let _ = attribution_div.set_attribute(
        "style",
        "position: fixed; right: 4px; bottom: 2px; z-index: 1; max-width: calc(100vw - 8px); box-sizing: border-box; overflow-wrap: break-word; background: rgba(255,255,255,0.7); padding: 0 4px; font: 11px system-ui, sans-serif; color: #333;",
    );
    let _ = root.append_child(&attribution_div);

    let panel = el(doc, "div");
    let _ = panel.set_attribute(
        "style",
        "position: fixed; top: 12px; left: 12px; z-index: 1; width: min(380px, calc(100vw - 24px)); max-width: calc(100vw - 24px); box-sizing: border-box; max-height: calc(100vh - 24px); overflow-y: auto; overflow-x: hidden; overflow-wrap: break-word; background: rgba(255,255,255,0.95); padding: 10px 12px; border-radius: 6px; font: 13px system-ui, sans-serif; box-shadow: 0 1px 4px rgba(0,0,0,0.3);",
    );

    // Datetime input
    let when_label = el(doc, "label");
    let _ = when_label.set_attribute("for", "when");
    let _ = when_label.set_attribute("style", "display: block; margin-bottom: 4px;");
    when_label.set_text_content(Some("Time (UTC)"));
    let _ = panel.append_child(&when_label);

    let datetime_input: web_sys::HtmlInputElement =
        el(doc, "input").dyn_into().expect("HtmlInputElement");
    let _ = datetime_input.set_attribute("id", "when");
    let _ = datetime_input.set_attribute("data-testid", "datetime");
    let _ = datetime_input.set_attribute("type", "datetime-local");
    let _ = datetime_input.set_attribute(
        "style",
        "min-height: 44px; max-width: 100%; box-sizing: border-box;",
    );
    let _ = panel.append_child(&datetime_input);

    // Time slider
    let slider_label = el(doc, "label");
    let _ = slider_label.set_attribute("for", "time-slider");
    let _ = slider_label.set_attribute(
        "style",
        "display: block; margin-top: 8px; margin-bottom: 4px;",
    );
    let _ = panel.append_child(&slider_label);

    let slider_input: web_sys::HtmlInputElement =
        el(doc, "input").dyn_into().expect("HtmlInputElement");
    let _ = slider_input.set_attribute("id", "time-slider");
    let _ = slider_input.set_attribute("data-testid", "time-slider");
    let _ = slider_input.set_attribute("type", "range");
    let _ = slider_input.set_attribute(
        "style",
        "width: 100%; max-width: 100%; min-height: 44px; margin: 0; box-sizing: border-box;",
    );
    let _ = panel.append_child(&slider_input);

    // Playback + Share permalink row
    let actions_row = el(doc, "div");
    let _ = actions_row.set_attribute(
        "style",
        "display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin-top: 6px;",
    );
    let play_button: web_sys::HtmlButtonElement =
        el(doc, "button").dyn_into().expect("HtmlButtonElement");
    let _ = play_button.set_attribute("type", "button");
    let _ = play_button.set_attribute("data-testid", "time-play-toggle");
    let _ = play_button.set_attribute(
        "style",
        "min-height: 44px; min-width: 44px; padding: 6px 10px;",
    );
    let _ = actions_row.append_child(&play_button);

    let share_link: web_sys::HtmlAnchorElement =
        el(doc, "a").dyn_into().expect("HtmlAnchorElement");
    let _ = share_link.set_attribute("data-testid", "share-url");
    let _ = share_link.set_attribute(
        "style",
        "display: inline-flex; align-items: center; min-height: 44px; padding: 0 4px; color: #2b6cb0;",
    );
    share_link.set_text_content(Some("Share permalink"));
    let _ = actions_row.append_child(&share_link);
    let _ = panel.append_child(&actions_row);

    // Sun angle readout
    let sun_div = el(doc, "div");
    let _ = sun_div.set_attribute("data-testid", "sun");
    let _ = sun_div.set_attribute("style", "margin-top: 6px; color: #555;");
    let _ = panel.append_child(&sun_div);

    let param_errors_container = el(doc, "div");
    let _ = panel.append_child(&param_errors_container);

    let hr1 = el(doc, "hr");
    let _ = hr1.set_attribute("style", "margin: 10px 0;");
    let _ = panel.append_child(&hr1);

    // Load data / Verify scene / File import
    let load_data_button: web_sys::HtmlButtonElement =
        el(doc, "button").dyn_into().expect("HtmlButtonElement");
    let _ = load_data_button.set_attribute("type", "button");
    let _ = load_data_button.set_attribute("data-testid", "load-data");
    let _ = load_data_button.set_attribute(
        "style",
        "min-height: 44px; min-width: 44px; padding: 6px 12px;",
    );
    let _ = panel.append_child(&load_data_button);

    let verify_scene_div = el(doc, "div");
    let _ = verify_scene_div.set_attribute("style", "color: #555;");
    let _ = panel.append_child(&verify_scene_div);

    let import_wrap = el(doc, "div");
    let _ = import_wrap.set_attribute("style", "margin-top: 8px;");
    let import_label = el(doc, "label");
    let _ = import_label.set_attribute("for", "import-provider-file");
    let _ = import_label.set_attribute("style", "display: block; margin-bottom: 4px;");
    import_label.set_text_content(Some("Import CityJSON / Overture JSON"));
    let _ = import_wrap.append_child(&import_label);

    let import_file_input: web_sys::HtmlInputElement =
        el(doc, "input").dyn_into().expect("HtmlInputElement");
    let _ = import_file_input.set_attribute("id", "import-provider-file");
    let _ = import_file_input.set_attribute("data-testid", "import-provider-file");
    let _ = import_file_input.set_attribute("type", "file");
    let _ = import_file_input.set_attribute("accept", ".json,.geojson,.city.json");
    let _ = import_file_input.set_attribute("style", "max-width: 100%; box-sizing: border-box;");
    let _ = import_wrap.append_child(&import_file_input);

    let import_error_div = el(doc, "div");
    let _ = import_error_div.set_attribute("role", "alert");
    let _ = import_error_div.set_attribute("data-testid", "import-error");
    let _ = import_error_div.set_attribute("style", "display: none; color: #a00; margin-top: 6px;");
    let _ = import_wrap.append_child(&import_error_div);
    let _ = panel.append_child(&import_wrap);

    let alerts_container = el(doc, "div");
    let _ = panel.append_child(&alerts_container);

    // Loaded scene section
    let scene_block = el(doc, "div");
    let _ = scene_block.set_attribute("style", "display: none; margin-top: 8px;");
    let scene_details_container = el(doc, "div");
    let _ = scene_block.append_child(&scene_details_container);

    let overlay_wrap = el(doc, "div");
    let _ = overlay_wrap.set_attribute("style", "margin-top: 6px;");
    let overlay_label = el(doc, "label");
    let _ = overlay_label.set_attribute("style", "display: flex; align-items: center; gap: 6px;");
    let quality_overlay_checkbox: web_sys::HtmlInputElement =
        el(doc, "input").dyn_into().expect("HtmlInputElement");
    let _ = quality_overlay_checkbox.set_attribute("type", "checkbox");
    let _ = quality_overlay_checkbox.set_attribute("data-testid", "quality-overlay-toggle");
    let _ = quality_overlay_checkbox.set_attribute(
        "style",
        "min-height: 20px; min-width: 20px; flex-shrink: 0;",
    );
    let _ = overlay_label.append_child(&quality_overlay_checkbox);
    append_span(
        doc,
        &overlay_label,
        "Quality overlay (footprint fill + text label; colour is not the only cue)",
    );
    let _ = overlay_wrap.append_child(&overlay_label);

    let quality_legend_ul = el(doc, "ul");
    let _ = quality_legend_ul.set_attribute("data-testid", "quality-legend");
    let _ = quality_legend_ul.set_attribute(
        "style",
        "display: none; margin: 4px 0 0; padding-left: 0; list-style: none;",
    );
    for qc in QualityClass::ALL {
        let li = el(doc, "li");
        let _ = li.set_attribute(
            "style",
            "display: flex; align-items: center; gap: 6px; margin-top: 2px;",
        );
        let badge = el(doc, "span");
        let _ = badge.set_attribute("aria-hidden", "true");
        let _ = badge.set_attribute(
            "style",
            &format!(
                "display: inline-block; width: 16px; height: 16px; flex-shrink: 0; background: {}; color: #fff; border: 1px solid #0003; text-align: center; font: bold 11px system-ui, sans-serif; line-height: 16px;",
                qc.color()
            ),
        );
        badge.set_text_content(Some(qc.label()));
        let _ = li.append_child(&badge);
        append_span(doc, &li, qc.words());
        let _ = quality_legend_ul.append_child(&li);
    }
    let _ = overlay_wrap.append_child(&quality_legend_ul);
    let _ = scene_block.append_child(&overlay_wrap);

    let grid_wrap = el(doc, "div");
    let _ = grid_wrap.set_attribute("style", "margin-top: 6px;");
    let toggle_grid_button: web_sys::HtmlButtonElement =
        el(doc, "button").dyn_into().expect("HtmlButtonElement");
    let _ = toggle_grid_button.set_attribute("type", "button");
    let _ = toggle_grid_button.set_attribute("data-testid", "toggle-spatial-grid");
    let _ = toggle_grid_button.set_attribute(
        "style",
        "min-height: 36px; min-width: 44px; padding: 4px 10px;",
    );
    toggle_grid_button.set_text_content(Some("Compute spatial solar heatmap (10\u{00d7}10)"));
    let _ = grid_wrap.append_child(&toggle_grid_button);

    let spatial_grid_container = el(doc, "div");
    let _ = spatial_grid_container.set_attribute("style", "display: none;");
    let _ = grid_wrap.append_child(&spatial_grid_container);
    let _ = scene_block.append_child(&grid_wrap);

    let building_buttons_wrapper = el(doc, "div");
    let _ = building_buttons_wrapper.set_attribute("style", "margin-top: 6px;");
    append_span(
        doc,
        &building_buttons_wrapper,
        "Buildings (click to inspect):",
    );
    let building_buttons_row = el(doc, "div");
    let _ = building_buttons_row.set_attribute(
        "style",
        "display: flex; flex-wrap: wrap; gap: 4px; margin-top: 2px;",
    );
    let _ = building_buttons_wrapper.append_child(&building_buttons_row);
    let _ = scene_block.append_child(&building_buttons_wrapper);

    let quality_inspector_container = el(doc, "div");
    let _ = scene_block.append_child(&quality_inspector_container);
    let _ = panel.append_child(&scene_block);

    let hr2 = el(doc, "hr");
    let _ = hr2.set_attribute("style", "margin: 10px 0;");
    let _ = panel.append_child(&hr2);

    // Observation point fieldset — STRICT TAB ORDER: obs-lat -> obs-lon -> set-point -> surface controls!
    let fieldset = el(doc, "fieldset");
    let _ = fieldset.set_attribute("style", "border: none; padding: 0; margin: 0;");
    let legend = el(doc, "legend");
    let _ = legend.set_attribute("style", "padding: 0; margin-bottom: 4px;");
    legend.set_text_content(Some("Observation point (keyboard-settable)"));
    let _ = fieldset.append_child(&legend);

    let lat_row = el(doc, "div");
    let _ = lat_row.set_attribute("style", "display: flex; align-items: center; gap: 6px;");
    let lat_label = el(doc, "label");
    let _ = lat_label.set_attribute("for", "obs-lat");
    let _ = lat_label.set_attribute("style", "display: inline-block; width: 70px;");
    lat_label.set_text_content(Some("Latitude"));
    let _ = lat_row.append_child(&lat_label);
    let obs_lat_input: web_sys::HtmlInputElement =
        el(doc, "input").dyn_into().expect("HtmlInputElement");
    let _ = obs_lat_input.set_attribute("id", "obs-lat");
    let _ = obs_lat_input.set_attribute("data-testid", "obs-lat");
    let _ = obs_lat_input.set_attribute("type", "number");
    let _ = obs_lat_input.set_attribute("step", "0.000001");
    let _ = obs_lat_input.set_attribute(
        "style",
        "min-height: 44px; width: 120px; max-width: 100%; box-sizing: border-box;",
    );
    let _ = lat_row.append_child(&obs_lat_input);
    let _ = fieldset.append_child(&lat_row);

    let lon_row = el(doc, "div");
    let _ = lon_row.set_attribute(
        "style",
        "display: flex; align-items: center; gap: 6px; margin-top: 4px;",
    );
    let lon_label = el(doc, "label");
    let _ = lon_label.set_attribute("for", "obs-lon");
    let _ = lon_label.set_attribute("style", "display: inline-block; width: 70px;");
    lon_label.set_text_content(Some("Longitude"));
    let _ = lon_row.append_child(&lon_label);
    let obs_lon_input: web_sys::HtmlInputElement =
        el(doc, "input").dyn_into().expect("HtmlInputElement");
    let _ = obs_lon_input.set_attribute("id", "obs-lon");
    let _ = obs_lon_input.set_attribute("data-testid", "obs-lon");
    let _ = obs_lon_input.set_attribute("type", "number");
    let _ = obs_lon_input.set_attribute("step", "0.000001");
    let _ = obs_lon_input.set_attribute(
        "style",
        "min-height: 44px; width: 120px; max-width: 100%; box-sizing: border-box;",
    );
    let _ = lon_row.append_child(&obs_lon_input);
    let _ = fieldset.append_child(&lon_row);

    let set_point_button: web_sys::HtmlButtonElement =
        el(doc, "button").dyn_into().expect("HtmlButtonElement");
    let _ = set_point_button.set_attribute("type", "button");
    let _ = set_point_button.set_attribute("data-testid", "set-point");
    let _ = set_point_button.set_attribute(
        "style",
        "min-height: 44px; min-width: 44px; margin-top: 6px; padding: 6px 12px;",
    );
    set_point_button.set_text_content(Some("Set point"));
    let _ = fieldset.append_child(&set_point_button);

    let click_hint = el(doc, "div");
    let _ = click_hint.set_attribute("style", "color: #777; margin-top: 2px;");
    click_hint.set_text_content(Some("Or click the map to set the point."));
    let _ = fieldset.append_child(&click_hint);

    // Oriented surface / facade controls placed after set-point in DOM tab order
    let surf_wrap = el(doc, "div");
    let _ = surf_wrap.set_attribute("style", "margin-top: 8px;");
    let preset_label = el(doc, "label");
    let _ = preset_label.set_attribute("for", "surface-preset");
    let _ = preset_label.set_attribute("style", "display: block; margin-bottom: 4px;");
    preset_label.set_text_content(Some("Receiving surface / facade orientation"));
    let _ = surf_wrap.append_child(&preset_label);

    let surface_preset_select: web_sys::HtmlSelectElement =
        el(doc, "select").dyn_into().expect("HtmlSelectElement");
    let _ = surface_preset_select.set_attribute("id", "surface-preset");
    let _ = surface_preset_select.set_attribute("data-testid", "surface-preset");
    let _ = surface_preset_select.set_attribute(
        "style",
        "min-height: 36px; width: 100%; max-width: 100%; box-sizing: border-box;",
    );
    for preset in SurfacePreset::ALL {
        let opt = el(doc, "option");
        let _ = opt.set_attribute("value", preset.as_str());
        opt.set_text_content(Some(preset.label()));
        let _ = surface_preset_select.append_child(&opt);
    }
    let _ = surf_wrap.append_child(&surface_preset_select);

    let angles_row = el(doc, "div");
    let _ = angles_row.set_attribute(
        "style",
        "display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin-top: 6px;",
    );
    let tilt_label = el(doc, "label");
    let _ = tilt_label.set_attribute("for", "surface-tilt");
    tilt_label.set_text_content(Some("Tilt (\u{00b0})"));
    let _ = angles_row.append_child(&tilt_label);
    let surface_tilt_input: web_sys::HtmlInputElement =
        el(doc, "input").dyn_into().expect("HtmlInputElement");
    let _ = surface_tilt_input.set_attribute("id", "surface-tilt");
    let _ = surface_tilt_input.set_attribute("data-testid", "surface-tilt");
    let _ = surface_tilt_input.set_attribute("type", "number");
    let _ = surface_tilt_input.set_attribute("min", "0");
    let _ = surface_tilt_input.set_attribute("max", "90");
    let _ = surface_tilt_input.set_attribute("step", "1");
    let _ = surface_tilt_input.set_attribute(
        "style",
        "width: 64px; min-height: 36px; box-sizing: border-box;",
    );
    let _ = angles_row.append_child(&surface_tilt_input);

    let az_label = el(doc, "label");
    let _ = az_label.set_attribute("for", "surface-azimuth");
    az_label.set_text_content(Some("Azimuth (\u{00b0})"));
    let _ = angles_row.append_child(&az_label);
    let surface_azimuth_input: web_sys::HtmlInputElement =
        el(doc, "input").dyn_into().expect("HtmlInputElement");
    let _ = surface_azimuth_input.set_attribute("id", "surface-azimuth");
    let _ = surface_azimuth_input.set_attribute("data-testid", "surface-azimuth");
    let _ = surface_azimuth_input.set_attribute("type", "number");
    let _ = surface_azimuth_input.set_attribute("min", "0");
    let _ = surface_azimuth_input.set_attribute("max", "360");
    let _ = surface_azimuth_input.set_attribute("step", "1");
    let _ = surface_azimuth_input.set_attribute(
        "style",
        "width: 72px; min-height: 36px; box-sizing: border-box;",
    );
    let _ = angles_row.append_child(&surface_azimuth_input);

    let _ = surf_wrap.append_child(&angles_row);
    let _ = fieldset.append_child(&surf_wrap);
    let _ = panel.append_child(&fieldset);

    let hr3 = el(doc, "hr");
    let _ = hr3.set_attribute("style", "margin: 10px 0;");
    let _ = panel.append_child(&hr3);

    // Analysis panel
    let analysis_panel = el(doc, "div");
    let _ = analysis_panel.set_attribute("data-testid", "analysis-panel");
    let _ = analysis_panel.set_attribute("role", "status");
    let _ = analysis_panel.set_attribute("aria-live", "polite");

    let analysis_body_container = el(doc, "div");
    let _ = analysis_panel.append_child(&analysis_body_container);

    let toggle_annual_button: web_sys::HtmlButtonElement =
        el(doc, "button").dyn_into().expect("HtmlButtonElement");
    let _ = toggle_annual_button.set_attribute("type", "button");
    let _ = toggle_annual_button.set_attribute("data-testid", "toggle-annual");
    let _ = toggle_annual_button.set_attribute(
        "style",
        "display: none; min-height: 44px; min-width: 44px; margin-top: 8px; padding: 6px 12px;",
    );
    let _ = analysis_panel.append_child(&toggle_annual_button);

    let annual_container = el(doc, "div");
    let _ = annual_container.set_attribute("style", "display: none;");
    let _ = analysis_panel.append_child(&annual_container);

    let _ = panel.append_child(&analysis_panel);
    let _ = root.append_child(&panel);

    let ui = DomUi {
        doc: doc.clone(),
        attribution_div,
        datetime_input,
        slider_label,
        slider_input,
        play_button,
        share_link,
        sun_div,
        param_errors_container,
        load_data_button,
        verify_scene_div,
        import_file_input,
        import_error_div,
        alerts_container,
        scene_block,
        scene_details_container,
        quality_overlay_checkbox,
        quality_legend_ul,
        toggle_grid_button,
        spatial_grid_container,
        building_buttons_wrapper,
        building_buttons_row,
        quality_inspector_container,
        obs_lat_input,
        obs_lon_input,
        set_point_button,
        surface_preset_select,
        surface_tilt_input,
        surface_azimuth_input,
        analysis_body_container,
        toggle_annual_button,
        annual_container,
    };

    (map_container, ui)
}

fn step_playback_once(model_rc: &Rc<RefCell<AppModel>>, ui: &DomUi) {
    {
        let mut m = model_rc.borrow_mut();
        let solar_lon = m
            .observation_point
            .map(|p| p.lon)
            .unwrap_or(m.state.center.lon);
        let day_win = solar_day_window(solar_lon, m.timestamp_ms);
        let step_ms = PLAYBACK_STEP_MINUTES * 60_000.0;
        let mut next = m.timestamp_ms + step_ms;
        if next > day_win.end {
            next = day_win.start;
        }
        m.timestamp_ms = next;
        m.state.timestamp_utc = format_iso8601_utc(next);
        m.recompute_shadows();
        m.recompute_analysis();
    }
    sync_map_and_dom(model_rc, ui);
}

fn wire_ui_events(model_rc: &Rc<RefCell<AppModel>>, ui: &DomUi) {
    // 1. Datetime input (`input` + `change`)
    for event_name in ["input", "change"] {
        let model = Rc::clone(model_rc);
        let ui_clone = clone_dom_ui(ui);
        let cb = Closure::<dyn FnMut()>::new(move || {
            let raw = ui_clone.datetime_input.value();
            let Some(ms) = parse_datetime_local_utc(&raw) else {
                return;
            };
            {
                let mut m = model.borrow_mut();
                clear_playback_timer(&mut m);
                if (m.timestamp_ms - ms).abs() < 0.5 {
                    return;
                }
                m.timestamp_ms = ms;
                m.state.timestamp_utc = format_iso8601_utc(ms);
                m.recompute_shadows();
                m.recompute_analysis();
            }
            sync_map_and_dom(&model, &ui_clone);
        });
        let _ = ui
            .datetime_input
            .add_event_listener_with_callback(event_name, cb.as_ref().unchecked_ref());
        cb.forget();
    }

    // 2. Time slider (`input` + `change`)
    for event_name in ["input", "change"] {
        let model = Rc::clone(model_rc);
        let ui_clone = clone_dom_ui(ui);
        let cb = Closure::<dyn FnMut()>::new(move || {
            let Ok(ms) = ui_clone.slider_input.value().parse::<f64>() else {
                return;
            };
            if !ms.is_finite() {
                return;
            }
            {
                let mut m = model.borrow_mut();
                clear_playback_timer(&mut m);
                if (m.timestamp_ms - ms).abs() < 0.5 {
                    return;
                }
                m.timestamp_ms = ms;
                m.state.timestamp_utc = format_iso8601_utc(ms);
                m.recompute_shadows();
                m.recompute_analysis();
            }
            sync_map_and_dom(&model, &ui_clone);
        });
        let _ = ui
            .slider_input
            .add_event_listener_with_callback(event_name, cb.as_ref().unchecked_ref());
        cb.forget();
    }

    // 3. Reduced-motion-safe Play / Pause toggle
    {
        let model = Rc::clone(model_rc);
        let ui_clone = clone_dom_ui(ui);
        let cb = Closure::<dyn FnMut()>::new(move || {
            if prefers_reduced_motion() {
                {
                    let mut m = model.borrow_mut();
                    clear_playback_timer(&mut m);
                }
                step_playback_once(&model, &ui_clone);
                return;
            }

            let currently_playing = model.borrow().playback_interval_id.is_some();
            if currently_playing {
                {
                    let mut m = model.borrow_mut();
                    clear_playback_timer(&mut m);
                }
                sync_map_and_dom(&model, &ui_clone);
                return;
            }

            let Some(win) = web_sys::window() else {
                return;
            };
            if model.borrow().playback_tick_closure.is_none() {
                let tick_model = Rc::clone(&model);
                let tick_ui = clone_dom_ui(&ui_clone);
                let tick_cb = Closure::<dyn FnMut()>::new(move || {
                    if prefers_reduced_motion() {
                        {
                            let mut m = tick_model.borrow_mut();
                            clear_playback_timer(&mut m);
                        }
                        sync_map_and_dom(&tick_model, &tick_ui);
                        return;
                    }
                    step_playback_once(&tick_model, &tick_ui);
                });
                model.borrow_mut().playback_tick_closure = Some(tick_cb);
            }
            let interval_res = {
                let m = model.borrow();
                let tick_cb = m
                    .playback_tick_closure
                    .as_ref()
                    .expect("playback_tick_closure");
                win.set_interval_with_callback_and_timeout_and_arguments_0(
                    tick_cb.as_ref().unchecked_ref(),
                    PLAYBACK_TICK_MS,
                )
            };
            if let Ok(id) = interval_res {
                model.borrow_mut().playback_interval_id = Some(id);
                sync_map_and_dom(&model, &ui_clone);
            }
        });
        let _ = ui
            .play_button
            .add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
        cb.forget();
    }

    // 4. Load data here (cancellable by generation counter)
    {
        let model = Rc::clone(model_rc);
        let ui_clone = clone_dom_ui(ui);
        let cb = Closure::<dyn FnMut()>::new(move || {
            let (map_handle, generation) = {
                let mut m = model.borrow_mut();
                if m.map_handle.is_null() || m.map_handle.is_undefined() {
                    return;
                }
                m.request_generation = m.request_generation.wrapping_add(1);
                m.scene_loading = true;
                m.scene_load_error = None;
                (m.map_handle.clone(), m.request_generation)
            };
            sync_map_and_dom(&model, &ui_clone);

            let cam = getCamera(&map_handle);
            let Some(lon) = js_f64(&cam, "lon") else {
                model.borrow_mut().scene_loading = false;
                sync_map_and_dom(&model, &ui_clone);
                return;
            };
            let Some(lat) = js_f64(&cam, "lat") else {
                model.borrow_mut().scene_loading = false;
                sync_map_and_dom(&model, &ui_clone);
                return;
            };

            let model_async = Rc::clone(&model);
            let ui_async = clone_dom_ui(&ui_clone);
            wasm_bindgen_futures::spawn_local(async move {
                let bbox = bbox_around(lon, lat, 500.0);
                let opts = SceneLoadOptions::new(bbox);
                let overpass = BrowserOverpassTransport;
                let dem = BrowserDemTransport;
                let dem_opt = if canDecodeImages() { Some(&dem) } else { None };
                let clock = PerformanceClock;
                let result = load_scene(&opts, &overpass, dem_opt, &clock).await;

                {
                    let mut m = model_async.borrow_mut();
                    if m.request_generation != generation {
                        return;
                    }
                    m.scene_loading = false;
                    match result {
                        Ok(loaded) => {
                            m.scene_load_error = None;
                            m.set_loaded_scene(loaded);
                        }
                        Err(failure) => {
                            m.scene_load_error = Some(failure.display_text());
                        }
                    }
                }
                sync_map_and_dom(&model_async, &ui_async);
            });
        });
        let _ = ui
            .load_data_button
            .add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
        cb.forget();
    }

    // 5. Provider file import (CityJSON / Overture / Overpass JSON)
    {
        let model = Rc::clone(model_rc);
        let ui_clone = clone_dom_ui(ui);
        let cb = Closure::<dyn FnMut()>::new(move || {
            let Some(files) = ui_clone.import_file_input.files() else {
                return;
            };
            let Some(file) = files.get(0) else {
                return;
            };
            let generation = {
                let mut m = model.borrow_mut();
                m.request_generation = m.request_generation.wrapping_add(1);
                m.scene_loading = false;
                m.import_error = None;
                m.request_generation
            };

            let model_async = Rc::clone(&model);
            let ui_async = clone_dom_ui(&ui_clone);
            wasm_bindgen_futures::spawn_local(async move {
                let read_res = readFileAsText(&file).await;
                ui_async.import_file_input.set_value("");

                if model_async.borrow().request_generation != generation {
                    return;
                }

                if !js_bool(&read_res, "ok") {
                    let err_msg = js_string(&read_res, "error")
                        .unwrap_or_else(|| "unable to read selected file".to_string());
                    model_async.borrow_mut().import_error = Some(err_msg);
                    sync_map_and_dom(&model_async, &ui_async);
                    return;
                }
                let raw_text = js_string(&read_res, "text").unwrap_or_default();

                let mut move_camera_to: Option<(JsValue, SceneOrigin, f64)> = None;
                {
                    let mut m = model_async.borrow_mut();
                    if m.request_generation != generation {
                        return;
                    }
                    let fallback_origin = SceneOrigin {
                        lon: m.state.center.lon,
                        lat: m.state.center.lat,
                    };
                    let had_prior_scene = m.loaded_scene.is_some();
                    let clock = PerformanceClock;
                    match import_provider_json(
                        &raw_text,
                        fallback_origin,
                        m.loaded_scene.as_ref(),
                        &clock,
                    ) {
                        Ok(loaded) => {
                            m.import_error = None;
                            m.scene_load_error = None;
                            if !had_prior_scene {
                                let new_origin = loaded.scene.origin;
                                m.state.center = Center {
                                    lat: new_origin.lat,
                                    lon: new_origin.lon,
                                };
                                m.state.zoom = 17.0;
                                move_camera_to = Some((m.map_handle.clone(), new_origin, 17.0));
                            }
                            m.set_loaded_scene(loaded);
                        }
                        Err(failure) => {
                            m.import_error = Some(failure.display_text());
                        }
                    }
                }
                if let Some((map_handle, origin, zoom)) = move_camera_to {
                    flyToCenter(&map_handle, origin.lon, origin.lat, zoom);
                }
                sync_map_and_dom(&model_async, &ui_async);
            });
        });
        let _ = ui
            .import_file_input
            .add_event_listener_with_callback("change", cb.as_ref().unchecked_ref());
        cb.forget();
    }

    // 6. Quality overlay checkbox
    {
        let model = Rc::clone(model_rc);
        let ui_clone = clone_dom_ui(ui);
        let cb = Closure::<dyn FnMut()>::new(move || {
            let checked = ui_clone.quality_overlay_checkbox.checked();
            model.borrow_mut().quality_overlay_on = checked;
            sync_map_and_dom(&model, &ui_clone);
        });
        let _ = ui
            .quality_overlay_checkbox
            .add_event_listener_with_callback("change", cb.as_ref().unchecked_ref());
        cb.forget();
    }

    // 7. Observation lat / lon inputs + Set point button
    {
        let model = Rc::clone(model_rc);
        let lat_el = ui.obs_lat_input.clone();
        let cb = Closure::<dyn FnMut()>::new(move || {
            model.borrow_mut().lat_input = lat_el.value();
        });
        let _ = ui
            .obs_lat_input
            .add_event_listener_with_callback("input", cb.as_ref().unchecked_ref());
        cb.forget();
    }
    {
        let model = Rc::clone(model_rc);
        let lon_el = ui.obs_lon_input.clone();
        let cb = Closure::<dyn FnMut()>::new(move || {
            model.borrow_mut().lon_input = lon_el.value();
        });
        let _ = ui
            .obs_lon_input
            .add_event_listener_with_callback("input", cb.as_ref().unchecked_ref());
        cb.forget();
    }
    {
        let model = Rc::clone(model_rc);
        let ui_clone = clone_dom_ui(ui);
        let cb = Closure::<dyn FnMut()>::new(move || {
            let lat_raw = ui_clone.obs_lat_input.value();
            let lon_raw = ui_clone.obs_lon_input.value();
            let (Ok(lat), Ok(lon)) = (lat_raw.trim().parse::<f64>(), lon_raw.trim().parse::<f64>())
            else {
                return;
            };
            if !lat.is_finite()
                || !(-90.0..=90.0).contains(&lat)
                || !lon.is_finite()
                || !(-180.0..=180.0).contains(&lon)
            {
                return;
            }
            {
                let mut m = model.borrow_mut();
                m.lat_input = lat_raw;
                m.lon_input = lon_raw;
                m.observation_point = Some(SceneOrigin { lon, lat });
                m.recompute_analysis();
            }
            sync_map_and_dom(&model, &ui_clone);
        });
        let _ = ui
            .set_point_button
            .add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
        cb.forget();
    }

    // 8. Oriented surface preset + custom tilt/azimuth controls
    {
        let model = Rc::clone(model_rc);
        let ui_clone = clone_dom_ui(ui);
        let cb = Closure::<dyn FnMut()>::new(move || {
            let val = ui_clone.surface_preset_select.value();
            let Some(preset) = SurfacePreset::parse(&val) else {
                return;
            };
            {
                let mut m = model.borrow_mut();
                m.surface_preset = preset;
                if let Some((t_deg, az_deg)) = preset.angles_deg() {
                    m.surface_tilt_deg = t_deg;
                    m.surface_azimuth_deg = az_deg;
                }
                m.recompute_analysis();
            }
            sync_map_and_dom(&model, &ui_clone);
        });
        let _ = ui
            .surface_preset_select
            .add_event_listener_with_callback("change", cb.as_ref().unchecked_ref());
        cb.forget();
    }
    for event_name in ["input", "change"] {
        let model = Rc::clone(model_rc);
        let ui_clone = clone_dom_ui(ui);
        let cb = Closure::<dyn FnMut()>::new(move || {
            let Ok(tilt) = ui_clone.surface_tilt_input.value().parse::<f64>() else {
                return;
            };
            if !tilt.is_finite() {
                return;
            }
            {
                let mut m = model.borrow_mut();
                m.surface_preset = SurfacePreset::Custom;
                m.surface_tilt_deg = tilt.clamp(0.0, 90.0);
                m.recompute_analysis();
            }
            sync_map_and_dom(&model, &ui_clone);
        });
        let _ = ui
            .surface_tilt_input
            .add_event_listener_with_callback(event_name, cb.as_ref().unchecked_ref());
        cb.forget();
    }
    for event_name in ["input", "change"] {
        let model = Rc::clone(model_rc);
        let ui_clone = clone_dom_ui(ui);
        let cb = Closure::<dyn FnMut()>::new(move || {
            let Ok(az) = ui_clone.surface_azimuth_input.value().parse::<f64>() else {
                return;
            };
            if !az.is_finite() {
                return;
            }
            {
                let mut m = model.borrow_mut();
                m.surface_preset = SurfacePreset::Custom;
                m.surface_azimuth_deg = az.clamp(0.0, 360.0);
                m.recompute_analysis();
            }
            sync_map_and_dom(&model, &ui_clone);
        });
        let _ = ui
            .surface_azimuth_input
            .add_event_listener_with_callback(event_name, cb.as_ref().unchecked_ref());
        cb.forget();
    }

    // 9. Annual summary toggle button
    {
        let model = Rc::clone(model_rc);
        let ui_clone = clone_dom_ui(ui);
        let cb = Closure::<dyn FnMut()>::new(move || {
            {
                let mut m = model.borrow_mut();
                m.annual_open = !m.annual_open;
                m.recompute_analysis();
            }
            sync_map_and_dom(&model, &ui_clone);
        });
        let _ = ui
            .toggle_annual_button
            .add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
        cb.forget();
    }

    // 10. Delegated click listener for building inspector buttons
    {
        let model = Rc::clone(model_rc);
        let ui_clone = clone_dom_ui(ui);
        let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |ev: web_sys::Event| {
            let Some(target) = ev.target() else {
                return;
            };
            let Ok(target_el) = target.dyn_into::<web_sys::Element>() else {
                return;
            };
            let Ok(Some(btn)) = target_el.closest("[data-building-id]") else {
                return;
            };
            let Some(b_id) = btn.get_attribute("data-building-id") else {
                return;
            };
            model.borrow_mut().selected_building_id = Some(b_id);
            sync_map_and_dom(&model, &ui_clone);
        });
        let _ = ui
            .building_buttons_row
            .add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
        cb.forget();
    }

    // 11. Spatial solar heatmap toggle (WebGPU with automatic CPU parity fallback)
    {
        let model = Rc::clone(model_rc);
        let ui_clone = clone_dom_ui(ui);
        let cb = Closure::<dyn FnMut()>::new(move || {
            let params_opt = {
                let mut m = model.borrow_mut();
                if m.spatial_grid_open {
                    m.clear_spatial_grid();
                    None
                } else {
                    let Some(key) = m.current_spatial_grid_key() else {
                        return;
                    };
                    let Some(loaded) = m.loaded_scene.clone() else {
                        return;
                    };
                    let center = m.observation_point.unwrap_or(loaded.scene.origin);
                    m.grid_request_generation = m.grid_request_generation.wrapping_add(1);
                    let expected_gen = m.grid_request_generation;
                    m.spatial_grid_key = Some(key);
                    m.spatial_grid_open = true;
                    m.spatial_grid_error = None;
                    m.spatial_grid_loading = true;
                    Some((
                        expected_gen,
                        m.scene_version,
                        loaded,
                        center,
                        m.timestamp_ms,
                        m.current_surface(),
                    ))
                }
            };
            sync_map_and_dom(&model, &ui_clone);
            let Some((expected_gen, expected_ver, loaded, center, ts_ms, surface)) = params_opt
            else {
                return;
            };

            let model_async = Rc::clone(&model);
            let ui_async = clone_dom_ui(&ui_clone);
            wasm_bindgen_futures::spawn_local(async move {
                let bbox = bbox_around(center.lon, center.lat, SPATIAL_GRID_RADIUS_M);
                let gpu = BrowserGpuExecutor;
                let clock = PerformanceClock;
                let res = analyze_spatial_grid(
                    &SpatialGridAnalysisRequest {
                        loaded: &loaded,
                        bbox,
                        cols: Some(SPATIAL_GRID_DIM),
                        rows: Some(SPATIAL_GRID_DIM),
                        observer_height_metres: None,
                        timestamp: ts_ms,
                        interval_minutes: Some(15.0),
                        surface,
                        linke_turbidity: None,
                    },
                    Some(&gpu),
                    &clock,
                )
                .await;

                {
                    let mut m = model_async.borrow_mut();
                    if !m.spatial_grid_open
                        || m.grid_request_generation != expected_gen
                        || m.scene_version != expected_ver
                    {
                        return;
                    }
                    m.spatial_grid_loading = false;
                    match res {
                        Ok(sg) => {
                            m.spatial_grid_geojson_str =
                                spatial_grid_to_geojson(&sg.grid).to_string();
                            m.spatial_grid_version = m.spatial_grid_version.wrapping_add(1);
                            m.spatial_grid = Some(sg);
                            m.spatial_grid_error = None;
                        }
                        Err(f) => {
                            m.spatial_grid = None;
                            m.spatial_grid_error = Some(f.display_text());
                        }
                    }
                }
                sync_map_and_dom(&model_async, &ui_async);
            });
        });
        let _ = ui
            .toggle_grid_button
            .add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
        cb.forget();
    }
}

fn wire_diagnostics_global(model_rc: &Rc<RefCell<AppModel>>, ui: &DomUi) {
    let collect_model = Rc::clone(model_rc);
    let attr_el = ui.attribution_div.clone();
    let on_collect =
        Closure::<dyn FnMut(f64) -> js_sys::Promise>::new(move |frame_sample_ms: f64| {
            let model = Rc::clone(&collect_model);
            let attr_div = attr_el.clone();
            wasm_bindgen_futures::future_to_promise(async move {
                // Read map camera & renderedFeatureCount BEFORE sampleFrames moves the camera!
                let (map_loaded, map_handle) = {
                    let m = model.borrow();
                    (m.map_loaded, m.map_handle.clone())
                };
                let attribution = attr_div
                    .text_content()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let rendered_feature_count = if map_loaded {
                    queryRenderedFeatureCount(&map_handle)
                        .as_f64()
                        .map(|n| n as usize)
                } else {
                    None
                };
                let camera = if map_loaded {
                    let cam_js = getCamera(&map_handle);
                    serde_wasm_bindgen::from_value::<CameraDiag>(cam_js).ok()
                } else {
                    None
                };

                let map_diag = MapDiag {
                    loaded: map_loaded,
                    style_url: Some(STYLE_URL.to_string()),
                    attribution,
                    rendered_feature_count,
                    camera,
                };

                let frames = if map_loaded && frame_sample_ms > 0.0 {
                    let raw = sampleFrames(&map_handle, frame_sample_ms).await;
                    if raw.is_null() || raw.is_undefined() {
                        None
                    } else {
                        let duration_ms = js_f64(&raw, "durationMs").unwrap_or(0.0);
                        let render_times = js_f64_vec(&raw, "renderTimes");
                        let idle_raf = js_f64(&raw, "idleRafCadenceFps").unwrap_or(0.0);
                        Some(build_frame_sample(duration_ms, &render_times, idle_raf))
                    }
                } else {
                    None
                };

                let shadow_geojson_js = if map_loaded {
                    getShadowSourceData(&map_handle).await
                } else {
                    JsValue::NULL
                };
                let grid_geojson_js = if map_loaded {
                    getGridSourceData(&map_handle).await
                } else {
                    JsValue::NULL
                };

                let diag = {
                    let m = model.borrow();
                    let obstacle_count = m.loaded_scene.as_ref().map(|ls| ls.building_count);
                    let terrain_status = m
                        .loaded_scene
                        .as_ref()
                        .and_then(|ls| ls.sources.iter().find(|s| s.kind == SourceKind::Terrain))
                        .map(|t| match &t.detail {
                            Some(d) => format!("{}: {d}", t.status.as_str()),
                            None => t.status.as_str().to_string(),
                        });

                    let mut provider_failures = Vec::new();
                    if let Some(ls) = &m.loaded_scene {
                        for f in &ls.failures {
                            provider_failures.push(f.display_text());
                        }
                    }
                    if let Some(an) = &m.analysis {
                        for f in &an.failures {
                            provider_failures.push(f.display_text());
                        }
                    }
                    if let Some(err) = &m.scene_load_error {
                        provider_failures.push(err.clone());
                    }
                    if let Some(err) = &m.analysis_error {
                        provider_failures.push(err.clone());
                    }
                    if let Some(err) = &m.shadow_failure {
                        provider_failures.push(err.clone());
                    }
                    for f in &m.shadow_limitations {
                        provider_failures.push(f.display_text());
                    }

                    let mut query_timings_ms = BTreeMap::new();
                    if let Some(ls) = &m.loaded_scene {
                        query_timings_ms.insert("sceneBuildingsMs".into(), ls.timings_ms.buildings);
                        query_timings_ms.insert("sceneTerrainMs".into(), ls.timings_ms.terrain);
                        query_timings_ms.insert("sceneTotalMs".into(), ls.timings_ms.total);
                    }
                    if let Some(an) = &m.analysis {
                        query_timings_ms
                            .insert("analysisVisibilityMs".into(), an.timings_ms.visibility);
                        query_timings_ms
                            .insert("analysisExposureMs".into(), an.timings_ms.exposure);
                    }
                    if let Some(ann) = &m.annual_analysis {
                        query_timings_ms.insert("analysisAnnualMs".into(), ann.elapsed_ms);
                    }

                    let selected_quality = m
                        .selected_building_id
                        .as_ref()
                        .and_then(|sel| {
                            m.loaded_scene
                                .as_ref()?
                                .scene
                                .buildings
                                .iter()
                                .find(|b| &b.id == sel)
                        })
                        .map(building_quality_summary);

                    let terrain_ref = m
                        .loaded_scene
                        .as_ref()
                        .and_then(|ls| ls.terrain_ref.as_ref());

                    let quality = QualityDiag {
                        selected_quality,
                        terrain_model: terrain_ref.map(|tr| tr.model.as_str().to_string()),
                        terrain_resolution_metres: terrain_ref.map(|tr| tr.resolution_metres),
                        conflict_count: m.loaded_scene.as_ref().map(|ls| ls.conflict_count),
                        overlay_on: m.quality_overlay_on,
                    };

                    let mut reasons = BTreeMap::new();
                    if frames.is_none() {
                        reasons.insert(
                            "frames".into(),
                            "frame sampling skipped or map absent".into(),
                        );
                    }
                    if obstacle_count.is_none() {
                        reasons.insert(
                            "obstacleCount".into(),
                            "no scene loaded yet at this location".into(),
                        );
                    }
                    if terrain_status.is_none() {
                        reasons.insert(
                            "terrainStatus".into(),
                            "no scene loaded yet at this location".into(),
                        );
                    }

                    let active_backend = m
                        .spatial_grid
                        .as_ref()
                        .map(|g| g.backend.as_str())
                        .unwrap_or("cpu");

                    Diagnostics {
                        ready: m.map_loaded,
                        state: Some(m.state.clone()),
                        param_errors: m.param_errors.clone(),
                        map: map_diag,
                        errors: js_string_array(&getCapturedErrors()),
                        unhandled_rejections: js_string_array(&getCapturedRejections()),
                        frames,
                        obstacle_count,
                        terrain_status,
                        provider_failures,
                        backend: active_backend,
                        sun: m.current_sun(),
                        query_timings_ms,
                        analysis: m.analysis.clone(),
                        annual_analysis: m.annual_analysis.clone(),
                        spatial_grid: m.spatial_grid.clone(),
                        quality,
                        reasons,
                    }
                };

                let json_str = serde_json::to_string(&diag)
                    .map_err(|e| JsValue::from_str(&format!("serialize diagnostics: {e}")))?;
                let obj = js_sys::JSON::parse(&json_str)?;
                js_sys::Reflect::set(
                    &obj,
                    &JsValue::from_str("shadowGeoJson"),
                    &shadow_geojson_js,
                )?;
                js_sys::Reflect::set(&obj, &JsValue::from_str("gridGeoJson"), &grid_geojson_js)?;
                Ok(obj)
            })
        });

    let paint_model = Rc::clone(model_rc);
    let on_wait_for_paint = Closure::<dyn FnMut() -> js_sys::Promise>::new(move || {
        let model = Rc::clone(&paint_model);
        wasm_bindgen_futures::future_to_promise(async move {
            let map_handle = model.borrow().map_handle.clone();
            if map_handle.is_null() || map_handle.is_undefined() {
                return Ok(JsValue::from_bool(false));
            }
            let res = waitForPaint(&map_handle, 5000.0).await;
            Ok(JsValue::from_bool(res.as_bool().unwrap_or(false)))
        })
    });

    registerDiagnosticsCallbacks(
        on_collect.as_ref().unchecked_ref(),
        on_wait_for_paint.as_ref().unchecked_ref(),
    );
    on_collect.forget();
    on_wait_for_paint.forget();
}

/// Boot the pure-Rust WASM application inside `#root`.
pub fn boot() -> Result<(), JsValue> {
    let win = web_sys::window().ok_or_else(|| JsValue::from_str("missing window"))?;
    let doc = win
        .document()
        .ok_or_else(|| JsValue::from_str("missing document"))?;
    let root = doc
        .get_element_by_id("root")
        .ok_or_else(|| JsValue::from_str("missing #root"))?;

    let search = win.location().search().unwrap_or_default();
    let parsed = parse_params_with_fallback(&search, js_sys::Date::now());

    let (map_container, ui) = build_dom_skeleton(&doc, &root);

    let mut initial_model = AppModel {
        state: parsed.state,
        timestamp_ms: parsed.timestamp_ms,
        param_errors: parsed.errors,
        map_handle: JsValue::NULL,
        map_loaded: false,
        observation_point: None,
        lat_input: String::new(),
        lon_input: String::new(),
        surface_preset: SurfacePreset::Horizontal,
        surface_tilt_deg: 0.0,
        surface_azimuth_deg: 180.0,
        loaded_scene: None,
        prepared_scene: None,
        scene_version: 0,
        pushed_scene_version: None,
        scene_loading: false,
        scene_load_error: None,
        import_error: None,
        request_generation: 0,
        shadow_geojson_str: empty_feature_collection().to_string(),
        pushed_shadow_key: None,
        shadow_skipped: None,
        shadow_failure: None,
        shadow_limitations: Vec::new(),
        point_day_cache_key: None,
        analysis: None,
        analysis_error: None,
        annual_open: false,
        annual_cache_key: None,
        annual_analysis: None,
        annual_error: None,
        selected_building_id: None,
        quality_overlay_on: false,
        spatial_grid_open: false,
        spatial_grid_loading: false,
        grid_request_generation: 0,
        spatial_grid_key: None,
        spatial_grid: None,
        spatial_grid_error: None,
        spatial_grid_geojson_str: empty_feature_collection().to_string(),
        spatial_grid_version: 0,
        pushed_grid_version: None,
        playback_interval_id: None,
        playback_tick_closure: None,
    };

    if let Some(scene_id) = initial_model.state.scene.clone()
        && let Some(vs) = verify_scene(&scene_id)
    {
        let lat_s = fmt_clean_f64(vs.observation_point.lat);
        let lon_s = fmt_clean_f64(vs.observation_point.lon);
        ui.obs_lat_input.set_value(&lat_s);
        ui.obs_lon_input.set_value(&lon_s);
        initial_model.observation_point = Some(vs.observation_point);
        initial_model.lat_input = lat_s;
        initial_model.lon_input = lon_s;
        initial_model.set_loaded_scene(vs.loaded);
    }

    let init_lon = initial_model.state.center.lon;
    let init_lat = initial_model.state.center.lat;
    let init_zoom = initial_model.state.zoom;

    let model_rc = Rc::new(RefCell::new(initial_model));

    wire_ui_events(&model_rc, &ui);
    wire_diagnostics_global(&model_rc, &ui);
    sync_map_and_dom(&model_rc, &ui);

    let on_map_load = {
        let model = Rc::clone(&model_rc);
        let ui_clone = clone_dom_ui(&ui);
        Closure::<dyn FnMut()>::new(move || {
            model.borrow_mut().map_loaded = true;
            sync_map_and_dom(&model, &ui_clone);
        })
    };

    let on_map_click = {
        let model = Rc::clone(&model_rc);
        let ui_clone = clone_dom_ui(&ui);
        Closure::<dyn FnMut(f64, f64)>::new(move |lon: f64, lat: f64| {
            let lat_s = format!("{lat:.6}");
            let lon_s = format!("{lon:.6}");
            ui_clone.obs_lat_input.set_value(&lat_s);
            ui_clone.obs_lon_input.set_value(&lon_s);
            {
                let mut m = model.borrow_mut();
                m.lat_input = lat_s;
                m.lon_input = lon_s;
                m.observation_point = Some(SceneOrigin { lon, lat });
                m.recompute_analysis();
            }
            sync_map_and_dom(&model, &ui_clone);
        })
    };

    let on_user_move_end = {
        let model = Rc::clone(&model_rc);
        let ui_clone = clone_dom_ui(&ui);
        Closure::<dyn FnMut(f64, f64, f64)>::new(move |lon: f64, lat: f64, zoom: f64| {
            {
                let mut m = model.borrow_mut();
                m.state.center = Center { lat, lon };
                m.state.zoom = zoom;
            }
            sync_map_and_dom(&model, &ui_clone);
        })
    };

    let hq_match_json = height_quality_color_match_expr().to_string();
    let qc_match_json = quality_class_color_match_expr().to_string();
    let map_handle = createMap(
        &map_container,
        STYLE_URL,
        init_lon,
        init_lat,
        init_zoom,
        &hq_match_json,
        &qc_match_json,
        on_map_load.as_ref().unchecked_ref(),
        on_map_click.as_ref().unchecked_ref(),
        on_user_move_end.as_ref().unchecked_ref(),
    );
    on_map_load.forget();
    on_map_click.forget();
    on_user_move_end.forget();

    model_rc.borrow_mut().map_handle = map_handle;
    sync_map_and_dom(&model_rc, &ui);

    Ok(())
}
