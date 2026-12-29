# OpenSun Agent & Contributor Rules

Priority order: `correctness -> scientific validity -> determinism -> verification -> simplicity -> robustness -> maintainability -> measured performance -> visual quality -> minimal dependencies`.

## 1. Commands

```sh
just setup                                   # Install wasm32 target, npm packages, Playwright Chromium
cargo test -p opensun-solar                  # Run a single crate's unit tests
cargo test -p opensun-validation ref15       # Run a single scientific reference test by name
just check                                   # Full local CI gate (fmt --check + lint + workspace tests)
just docs-check                              # Doctests, examples, rustdoc (-D warnings), Markdown/HTML links
just build                                   # Build production WASM + MapLibre bundle in dist/
OPENSUN_E2E_PORT=4185 npm run test:e2e       # Run all 37 headless Chromium Playwright E2E scenarios
```

## 2. Stack & Pinned Versions

- **Rust**: Stable (`edition = "2024"`, `unsafe_code = "forbid"` across workspace).
- **WASM / Browser**: `wasm-bindgen = "=0.2.131"` (must match `wasm-bindgen-cli 0.2.131`), `web-sys = "0.3"`, `serde = "1.0"`, `serde_json = "1.0"`, `maplibre-gl = "^5.24.1"`.
- **Verification**: `@playwright/test = "^1.55.0"`, `typescript = "^5.9.2"`, offline Python `pvlib == 0.15.2` reference fixtures.

## 3. Architecture Map

Downward dependency DAG enforced mechanically by `cargo xtask check-architecture`:

- `src/lib.rs` (root `opensun` façade) & `examples/` — Curated public Rust re-exports and runnable usage examples.
- `crates/data-model` — Authoritative WGS84 world model, `DataQualityResult`, `Failure`, GeoJSON boundary validator.
- `crates/solar` — NREL SPA, orbital distance, Ineichen-Perez `DNI`/`GHI`/`DHI`, TMY monthly climate calibration, sun-path solstice arcs, Hay-Davies `GTI`, NREL PVWatts v5 yield.
- `crates/geometry` — WGS84 <-> local metric ENU, polygons-with-holes, 3D LoD2 roof meshes, Möller–Trumbore rays & planar shadows.
- `crates/terrain` — Terrarium/Mapbox DEM decoding, bilinear grid, curvature/refraction horizon march.
- `crates/provider-{osm,overture,cityjson}` — Untrusted external geodata parsers & 6th-order Krüger UTM/ETRS89 CRS reprojection.
- `crates/shadow-cpu` — **Authoritative deterministic `f64` reference engine** (visibility, 3D roofs, 3D roof/facade solar potential, DEM-draped shadows, `SVF`, phenology, `GTI`, climate-adjusted annual & 2D spatial grids).
- `crates/shadow-gpu` — Private `f32` buffer packer, W3C WebGPU WGSL compute shader, `f32` emulator, and `validate_gpu_parity`.
- `crates/analysis` — Multi-provider union-find conflation, Canopy Height Model (`CHM`) & `.obj` 3D sandbox orchestration, PVGIS TMY parser, and parity-gated GPU->CPU fallback.
- `crates/opensun-web` — `wasm32-unknown-unknown` UI (`web-sys`), WebGL 3D surface layer, Street 3D basemap & Nominatim geocoder, MapLibre/WebGPU bridge, and `window.__opensun` E2E seam.
- `crates/validation` & `tests/` — `629`-case `pvlib` suite, `REF-01..16`, `DQ-01..12`, Rust integration tests, and Playwright E2E (`tests/e2e/`).
- `crates/xtask` — Architecture DAG, SPDX license audit, WASM bundler, and local static HTTP server.

Canonical deep dives:
- System boundaries & Mermaid data flow: [docs/explanation/architecture.md](docs/explanation/architecture.md) & [docs/adr/](docs/adr/)
- World model & conflation contracts: [docs/reference/data-model.md](docs/reference/data-model.md)
- Tolerances & validation benchmarks: [docs/explanation/scientific-validation.md](docs/explanation/scientific-validation.md)
- Software & geodata licensing: [docs/explanation/licensing.md](docs/explanation/licensing.md)
- Verification routing & execution state: [docs/guides/verification-and-workflow.md](docs/guides/verification-and-workflow.md) & [docs/reference/project-state.md](docs/reference/project-state.md)

## 4. Hard Rules

### ALWAYS
- Keep **Caveman** concise communication ON for agent chat, handoffs, and state updates (compress prose, never code, numbers, tolerances, paths, or errors).
- Use `opensun-shadow-cpu` (`f64`, ordered `BTreeMap`/`BTreeSet`) as deterministic scientific truth; units are **metres**, **radians**, **UTC epoch ms**, **WGS84 degrees at geo boundaries**, **local metric ENU** internally.
- Validate untrusted data once at provider/router boundaries; preserve `DataQualityResult` and `Failure::DataLimitation` disclosures so uncertain/inferred geometry is never presented as surveyed.
- Validate WebGPU output against `opensun-shadow-cpu` via `validate_gpu_parity` with automatic CPU fallback.
- Satisfy the matching verification gate (`just check`, `just docs-check`, targeted/full Playwright CLI E2E + inspected screenshots for UI) with real command evidence before claiming `VERIFIED`.
- Isolate subagent file ownership before fan-out (`Sonnet` builds/investigates/integrates; `Opus` critiques only with `PASS | FAIL` + ranked defects).

### ASK FIRST
- Adding any new Cargo or npm dependency (must justify complexity avoided, bundle cost, and permissive SPDX licence).
- Changing public crate types, URL parameter contracts (`docs/reference/url-parameters.md`), or `window.__opensun` diagnostics shape.
- Pushing to any branch other than a feature/PR branch (`main` requires Pull Requests).

### NEVER
- Derive scientific truth from pixels, WebGL/MapLibre camera visibility, DOM state, or unverified `f32` GPU output.
- Relax scientific tolerances (`0.0005°` `pvlib` SPA, `1e-6 m` / `1e-9 h` reference bounds, `GpuParityTolerance`) to pass tests.
- Copy GPL/AGPL/LGPL/SSPL (`SOLWEIG`/`UMEP`) or unlicensed (`ShadeMap`) code into the Apache-2.0 codebase.
- Introduce `unsafe` blocks, `HashMap`/`HashSet` in result-affecting paths, wall-clock reads in core crates, or catch-all `utils.rs`/`helpers.rs`/`common.rs`/`misc.ts` modules.
- Silently swallow provider/parse failures, average conflicting provider heights, or fabricate 3D roof ridge geometry from scalar tags.
