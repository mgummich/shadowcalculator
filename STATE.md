# OpenSun State

## Phase / Wave

Phase 1 + Phase 2 + Phase 3 + Phase 4 complete in 100% pure Rust + WebAssembly (`Cargo.toml`, 12 crates under `crates/*`, `wasm32-unknown-unknown` frontend `crates/opensun-web`). Legacy TypeScript packages (`packages/*`, `apps/web`, `scripts/*`, `vitest`) deleted. PR #3 (`SECURITY.md`) merged (`34bbfd2`).

## IDs / Status / Ownership

| ID | Status | Owner | Files | Evidence |
| --- | --- | --- | --- | --- |
| GH-PR3 | VERIFIED | integrator | `SECURITY.md`, `.github/workflows/pages.yml` | PR #3 merged; CI concurrency split (`build` per-ref, `deploy` `pages`) |
| GH-SEC | VERIFIED | integrator | `Cargo.lock`, `package.json`, `package-lock.json`, `THIRD_PARTY_NOTICES.md` | 104 legacy npm deps removed; `npm audit` 0 vulns; `cargo xtask check-licenses` 0 copyleft/unknown |
| RS-CORE | VERIFIED | integrator | `crates/{data-model,geometry,solar}` | Pure Rust world model, WGS84 ENU, ray/prism shadows, NREL SPA + `earth_sun_distance_au` |
| RS-TERRAIN | VERIFIED | builder (`723475b8`) | `crates/terrain` | 49 tests: slippy tiles, Terrarium/Mapbox decode, `BTreeMap` bilinear grid, curvature horizon march, DEM fallback |
| RS-PROVIDERS | VERIFIED | builder (`9d582dc0`) + integrator | `crates/provider-{osm,overture,cityjson}` | 29 tests: Overpass/OSM, Overture GERS + cross-refs, CityJSON 1.1 LoD + strict CRS/transform validation |
| P3-IRRAD | VERIFIED | integrator | `crates/solar/src/irradiance.rs` | ICAO pressure ratio, Kasten-Young (1989) air mass, pressure-corrected Ineichen-Perez (2002 + Erratum) GHI & DNI (`bnci_2` cap), POA direct irradiance |
| P3-SURFACE | VERIFIED | builder (`602e5045`) + integrator | `crates/solar/src/irradiance.rs`, `crates/shadow-cpu/src/visibility.rs` | `SurfaceOrientation` (`tilt_rad`, `azimuth_rad`), `SELF_SHADE_COS_EPS = 1e-12`, `Occlusion::SurfaceSelfShaded` |
| P3-PHENOLOGY | VERIFIED | builder (`602e5045`) | `crates/shadow-cpu/src/{scene,visibility}.rs` | Half-open `[leaf_on_start, leaf_on_end)` NH + SH wrapped DOY window, Konarska et al. (2014) `0.55` winter bare-crown transmission + limitation |
| P3-ANNUAL | VERIFIED | builder (`602e5045`) + integrator | `crates/shadow-cpu/src/{exposure,annual}.rs`, `crates/analysis/src/point_analysis.rs` | 12 monthly representative days + 365/366 full-year mode + 4 cardinal days; `analyze_point` 288 interior midpoints == `24.0 h` polar day |
| P4-IMPORT | VERIFIED | integrator | `crates/analysis/src/scene_load.rs` | `import_provider_json` for CityJSON, Overture GeoJSON/rows, Overpass JSON; lossless `LoadedScene.candidates` cross-provider conflation |
| P4-WEB | VERIFIED | builder (`fe10f8e9`) + integrator | `crates/opensun-web`, `e2e/phase3-phase4.spec.ts` | `wasm-bindgen`/`web-sys` HUD, MapLibre 3D buildings + vegetation + transmission-weighted shadows, surface presets, annual panel, file import, reduced-motion playback, `?t=` permalink |
| RS-GATES | VERIFIED | integrator | `crates/xtask` | `check-architecture` (`HashMap`/clock/dep-DAG/stdout guards), `check-licenses` (nested `node_modules`, SPDX allowlist, stale-row guard), `build-web`, `serve`, `verify` (incl. `wasm32` clippy) |
| RS-VALID | VERIFIED | builder (`eba1430e`) + integrator | `crates/validation` | 35 validation suites: 629 `pvlib` SPA cases, pins, `REF-01..REF-12`, `DQ-01..DQ-12`, `candidate_invariants`, 43-perm conflation, 24x4 sky duality |
| RS-CRITIC | VERIFIED | critic (`528ab5d6`) | — | Round 1 FAIL (10 defects); all 10 fixed and pinned; Round 2 PASS (0 defects) |

## Baseline & Verification

- `cargo xtask check-architecture`: PASS (12 crates DAG, no platform/random crates or `HashMap`/`HashSet`/clock reads in core, no `e2e` internal imports).
- `cargo xtask check-licenses`: PASS (28 Cargo crates + nested `node_modules` packages audited against SPDX permissive allowlist, `THIRD_PARTY_NOTICES.md` exact table match, `maplibre-gl` full license copied).
- `cargo clippy --workspace --all-targets -- -D warnings` + `cargo clippy --package opensun-web --target wasm32-unknown-unknown -- -D warnings`: 0 warnings.
- `cargo test --workspace`: 171 Rust unit & validation tests pass, 0 failures.
- `npm audit`: 0 vulnerabilities (43 E2E/basemap packages).
- `npm run test:e2e`: 31/31 headless Chromium Playwright scenarios pass (`e2e/{scenarios,verify-scenes,failures,accessibility,interactions,quality,phase3-phase4}.spec.ts`), screenshots inspected.

## Scientific Validation

- **SPA vs `pvlib` 0.15.2 (629 cases)**: max `|d_elevation| = 5.04e-12 deg`, max `|d_azimuth| = 1.38e-11 deg`, max angular separation `1.21e-6 deg` (all <= `0.0005 deg` tolerance). NREL Appendix A.5 worked example within `0.001 deg`.
- **`REF-01..REF-08`**: analytic shadow reach (`1e-6 m`), ray transition, DEM ridge horizon, determinism, quantization bound, OSM tag hierarchy, polar day/night (`24.0 h` / `0.0 h`), SH azimuth, 519 m DEM shadow datum.
- **`REF-09..REF-12`**: N/E/S/W vertical facades + 90 deg grazing `SurfaceSelfShaded` + 60 deg tilted roof (`cos = 1.0`) + `tilt = 0` parity; 10 quantitative Ineichen-Perez (2002 + Erratum) pressure-corrected DNI & GHI vectors (`0..6000 m`, `T_L = 1.5..5.5`, `DNI * sin(alt) <= GHI`); deciduous NH `[121, 305)` & SH `[305, 121)` & empty `[150, 150)` phenology; 24x4 sky shadow-visibility duality, 43-permutation conflation invariance, `import_provider_json` order invariance, `+48N` vs `-48S` solstice reversal.

## Performance (Measured)

- Full 171-test Rust workspace execution (incl. 629 `pvlib` cases, 9600-ray duality sweep, 43-permutation conflation, 366-day full-year integration): `< 0.25 s` test binaries.
- Production WASM bundle (`dist/opensun_web_bg.wasm`, `opt-level = 3`, `lto = "thin"`): `1214.0 KiB` uncompressed, zero JS framework runtime.

## Durable Decisions

- CPU Rust crate `opensun-shadow-cpu` is sole scientific reference (`f64`, SI metres/radians, UTC epoch ms, `BTreeMap`/`BTreeSet` determinism).
- `opensun-solar` owns civil calendar conversions (`is_leap_year`, `days_in_month`, `days_from_civil`, `civil_from_days`), NREL SPA, and pressure-corrected Ineichen-Perez clear-sky DNI/GHI/POA irradiance.
- `analyze_point` evaluates `288` interior 5-minute solar-day midpoints (`day.start + half ..= day.end - half`) via `point_exposure_in_window`, matching `analyze_annual` integration without double-counting midnight.
- `LoadedScene.candidates` preserves normalized `BuildingCandidate` provenance across sequential `import_provider_json` merges (`is_part`, `cross_refs`, per-field quality) without lossy obstacle reconstruction.
- Permalinks use query-relative `?t=...` so subpath deployments (`/shadowcalculator/`) resolve without escaping base path.
- `opensun-web` uses delegated click handling for building rows and one stored `Closure` for playback interval ticks (zero per-render or per-toggle WASM closure leaks).

## Blockers / Known Limitations

- Live Overpass and AWS Terrain Tiles endpoints not hit in automated tests by design (network-free determinism; manual `curl` probes documented in `docs/DEVELOPMENT.md`).
- CityJSON projected CRS (`EPSG != 4326/4979`, `OGC != CRS84`) rejected explicitly with `Failure::UnsupportedCapability` rather than unverified reprojection.
- Building shadows extrude flat prisms to `roof_height` (eaves); pitched-roof `ridge_height` recorded in provenance and disclosed in inspector.
- Planar shadow polygon display projects onto one horizontal datum plane at `Scene.origin` ground elevation (limitation surfaced on DEM scenes; point ray-vs-prism and terrain horizon march use exact 3D heights).
- Clear-sky irradiance models direct beam under Ineichen-Perez (2002) with Linke turbidity `T_L` (default `3.0`); cloud cover and diffuse sky radiation disclosed as `DataLimitation`.

## Next Action & Minimal Resume Context

- Milestone complete (Phase 1–4 pure Rust/WASM, `R-CRITIC` PASS). Optional future phase: WebGPU compute acceleration validated against `opensun-shadow-cpu`, or verified offline CityJSON projected-CRS datum transformation.
- Workspace entrypoints: `crates/xtask/src/main.rs` (`cargo xtask verify`), `crates/opensun-web/src/app.rs` (`boot`), `crates/analysis/src/{scene_load,point_analysis,conflate}.rs`, `crates/shadow-cpu/src/{visibility,shadows,exposure,annual}.rs`, `crates/solar/src/{lib,irradiance}.rs`.
