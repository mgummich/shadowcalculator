# OpenSun State

## Phase / Wave

Phases 1–7 complete in 100% pure Rust + WebAssembly (`Cargo.toml`, 13 crates under `crates/*`, `wasm32-unknown-unknown` frontend `crates/opensun-web`, optional W3C WebGPU compute acceleration `crates/shadow-gpu` parity-checked against authoritative `crates/shadow-cpu`). Zero external dependencies added in Phases 5–7 (`28` Cargo crates, `32` audited npm packages, `0` `npm audit` vulnerabilities).

## IDs / Status / Ownership

| ID | Status | Owner | Files | Evidence |
| --- | --- | --- | --- | --- |
| PHASES-1-4 | VERIFIED | integrator + builders | `crates/*`, `e2e/*` | Merged on `main` (`c2a6a96`, PR #11); GitHub Pages run `52349547133` green; 0 open issues/PRs/Dependabot alerts |
| P5-CRS | VERIFIED | builder (`845d9aaa`) | `crates/provider-cityjson/src/{crs,parse,lib}.rs` | 6th-order Krüger Transverse Mercator (`EPSG:25828..=25838` ETRS89/GRS80, `32601..=32660` & `32701..=32760` WGS84 UTM), `< 0.1 mm` round-trip, `[100k, 900k] x [0, 10M]` bounds, provenance assumption |
| P5-ROOF3D | VERIFIED | integrator + builders (`845d9aaa`, `a01592b2`) | `crates/data-model/src/quality.rs`, `crates/geometry/src/roof3d.rs`, `crates/provider-cityjson/src/parse.rs`, `crates/shadow-cpu/src/{scene,visibility,shadows}.rs` | Surveyed LoD >= 2 `RoofResult.faces_3d`, Newell-plane ear-clipping triangulation, Möller–Trumbore + gable-curtain ray/shadow casting, 12-azimuth 3D duality (`REF-13`) |
| P5-DEM-DRAPE | VERIFIED | builder (`a01592b2`) | `crates/shadow-cpu/src/shadows.rs` | `ProjectedShadowsOptions.drape_on_terrain`, `<= 25 m` edge subdivision + 24-step ray-vs-DEM bisection (`< 1e-4 m`), analytic upslope `8.00 m` & downslope `13.333 m` verified (`REF-14`) |
| P6-SVF-GTI-PV | VERIFIED | integrator + builder (`a01592b2`) | `crates/solar/src/irradiance.rs`, `crates/shadow-cpu/src/{svf,visibility,exposure,annual}.rs` | Hemispherical `sky_view_factor` (exact $\sin^2\alpha$ band weights), clear-sky `DHI`, Hay-Davies (1980) anisotropic `GTI` (`GTI == GHI` horizontal closure), NREL PVWatts v5 `kWh/kWp` yield (`REF-15`) |
| P7-GRID-GPU | VERIFIED | integrator + builders (`a01592b2`, `08b358ad`) | `crates/shadow-cpu/src/grid.rs`, `crates/shadow-gpu/src/{pack,wgsl,emulate,parity,lib}.rs`, `crates/analysis/src/spatial_grid.rs` | 2D `spatial_exposure_grid` (`<= 4096` cells), `SPATIAL_GRID_WGSL` (`@workgroup_size(64)`, 2 uniform + 8 storage buffers), `emulate_wgsl_f32`, `validate_gpu_parity` + automatic CPU fallback (`REF-16`) |
| P5-7-WEB-E2E | VERIFIED | integrator | `crates/opensun-web/src/{app,bridge,diagnostics,map_geojson}.rs`, `static/maplibre-bridge.js`, `tests/e2e/phase5-phase7.spec.ts` | 3D roof inspector status, SVF/GTI/PV readout, accessible `10x10` spatial heatmap overlay (colour tier + `"Xh"` text label), WebGPU browser bridge + CPU fallback, 34 Playwright E2E scenarios |
| P5-7-CRITIC | VERIFIED | critic (`528ab5d6`) | `crates/*`, `tests/e2e/*`, `docs/*` | Round 1 surfaced 6 defects (all fixed + regression-tested); Round 2 `PASS` (`0` defects) |
| OSS-BLUEPRINT | VERIFIED | integrator | `justfile`, `.github/*`, `src/lib.rs`, `examples/*`, `tests/*`, `docs/*` | Standardized `justfile` interface, Diátaxis `docs/` + `adr/` + `assets/` + `llms.txt`, root `opensun` library façade, runnable `examples/solar_shadow_gti.rs`, Cargo `benches/`, black-box `tests/`, and CI doc-rot guardrails |
| PERF-SIMPLIFY | VERIFIED | integrator | `crates/solar/*`, `crates/shadow-cpu/*`, `crates/analysis/*`, `crates/opensun-web/*`, `crates/xtask/*` | Flat binary `ObstacleBvh`, tile-cached `TileSampler`, centralized `PreparedClearSkyGti`, stateless `PreparedScene` reuse (`analyze_point_with_prepared`), and hardened `xtask serve` (`431` header bounds) |
| SHADOWMAP-PARITY | VERIFIED | integrator | `crates/solar/src/{climate,sun_path}.rs`, `crates/shadow-cpu/src/{surface_solar,annual}.rs`, `crates/analysis/src/{climate,surface_solar,canopy,sandbox}.rs`, `crates/opensun-web/*`, `tests/e2e/shadowmap-parity.spec.ts` | Street 3D basemap + 3D terrain + viewport auto-stream, WebGL 3D roof/facade solar potential, Nominatim search + local timezone + 3D sun-path dome, CHM canopy + open catalogs, Digital Twin Sandbox + `.obj` import, and EU JRC PVGIS TMY calibration |

## Baseline & Verification

- `cargo xtask check-architecture`: PASS (root `opensun` façade + 13 `crates/*` DAG, no platform/random crates or `HashMap`/`HashSet`/clock reads in core, no `tests/e2e` internal imports).
- `cargo xtask check-licenses`: PASS (Cargo crates + npm packages audited against SPDX allowlist, 0 copyleft/unknown, exact `docs/reference/third-party-notices.md` match).
- `cargo clippy --workspace --all-targets -- -D warnings` + `cargo clippy --package opensun-web --target wasm32-unknown-unknown -- -D warnings`: 0 warnings.
- `cargo test --workspace`: All Rust unit, scientific validation, doctest, example, and integration tests pass, 0 failures.
- `npm run test:e2e`: 37 headless Chromium Playwright scenarios (`tests/e2e/{scenarios,verify-scenes,failures,accessibility,interactions,quality,phase3-phase4,phase5-phase7,shadowmap-parity}.spec.ts`).

## Scientific Validation

- **SPA vs `pvlib` 0.15.2 (629 cases)**: max `|d_elevation| = 5.04e-12 deg`, max `|d_azimuth| = 1.38e-11 deg` (`<= 0.0005 deg`).
- **`REF-01..REF-12`**: Phase 1–4 geometric, DEM datum, Ineichen-Perez pressure-corrected DNI/GHI, oriented facade grazing self-shading, deciduous phenology, 43-permutation conflation, 24x4 sky duality.
- **`REF-13..REF-16`**:
  - `REF-13`: 6th-order Krüger UTM/ETRS89 round-trip `< 0.1 mm` across 5 global zones + `EPSG:25832` Munich LoD2 3D gabled roof `9.0 m` ridge shadow & 12-azimuth duality.
  - `REF-14`: 25% upslope (`8.00 m`) and downslope (`13.333 m`) DEM-draped shadow reach within `< 3 cm` + sloped-ground visibility duality.
  - `REF-15`: Analytical empty-sky SVF (`1.0` horizontal, `0.5` vertical wall, `(1 + cos 35 deg)/2` tilted), 45 deg circular courtyard SVF `~0.50`, `48.14N` annual PV yield ordering South 35 deg > Horizontal > North 90 deg.
  - `REF-16`: 10x10 multi-obstacle spatial grid WGSL `f32` parity (`mean_sun_hours_diff < 0.05 h`, `mean_irradiation_rel_diff < 0.01`) + automatic CPU fallback on simulated WebGPU device loss and corrupted GPU output.

## Performance (Measured)

- Full Rust workspace test suite (incl. 629 `pvlib` cases, 3D roof duality, 1296-ray courtyard SVF, 10x10 CPU+WGSL spatial grids): `~1.4 s` debug test binaries.
- Urban `--release` benchmark (`cargo bench -p opensun-analysis --bench urban_workloads`, 900 candidates -> 300 buildings incl. 100 LoD2 3D roofs + 9 zoom-14 DEM tiles): `conflate = 17.12 ms`, `analyze_point_dem = 3.10 ms`, `annual_365d = 76.51 ms`, `spatial_grid_16x16_dem = 425.93 ms` (WebGPU parity), `prepared_slider_60f = 161.19 ms` (`2.69 ms/frame`).
- Production WASM bundle (`dist/opensun_web_bg.wasm`, `opt-level = 3`, `lto = "thin"`): `1488.5 KiB` uncompressed, zero JS framework or `wgpu` bloat.

## Durable Decisions

- `opensun-shadow-cpu` (`f64`) remains sole scientific truth; `opensun-shadow-gpu` (`f32` WGSL) is strictly verified against CPU via `validate_gpu_parity` on every spatial grid run, falling back automatically to CPU on any unavailability, error, or tolerance breach.
- 3D roof faces (`RoofResult.faces_3d`) are populated only from surveyed 3D geometry (CityJSON LoD >= 2 `RoofSurface`, where `AuthoritativeLod` eaves geometry takes rank-5 precedence over `attributes.measuredHeight`) and retained in conflation only when `roof`, `height`, and `footprint` come from the same winning candidate; scalar-only OSM/Overture roof tags never fabricate 3D ridge geometry.
- CityJSON projected CRS reprojection supports closed-form UTM/ETRS89 (`EPSG:25828..=25838`, `32601..=32660`, `32701..=32760`) with explicit tectonic datum assumption; non-UTM national/compound CRSs fail loudly with `UnsupportedCapability`.

## Blockers / Known Limitations

- Live Overpass / Terrarium endpoints not queried in offline test suite by design.
- Non-UTM national grid CRSs (e.g. `EPSG:27700` OSGB36, compound `EPSG:7415`) rejected explicitly with `Failure::UnsupportedCapability`.
- `spatial_exposure_grid` precomputes solar trajectory at grid bbox center (accurate for urban/district scales `< 10 km`).
- Clear-sky GTI & PVWatts v5 (`14%` default loss, `0.20` default albedo) model cloud-free radiation by default; optional EU JRC PVGIS (`MRcalc` / TMY) monthly horizontal & diffuse calibration adjusts annual beam and diffuse totals when loaded.

## Next Action & Minimal Resume Context

- Milestone complete (`Phases 1–7` verified in pure Rust + WebAssembly + optional WebGPU compute parity, `201` Rust tests + `34/34` Playwright E2E + Critic `PASS`).
- Entrypoints: `crates/provider-cityjson/src/crs.rs`, `crates/geometry/src/roof3d.rs`, `crates/solar/src/irradiance.rs`, `crates/shadow-cpu/src/{svf,grid,shadows}.rs`, `crates/shadow-gpu/src/{pack,wgsl,emulate,parity}.rs`, `crates/analysis/src/spatial_grid.rs`, `crates/opensun-web/src/app.rs`.
