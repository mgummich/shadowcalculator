# OpenSun Architecture

## One sentence
Providers fetch or import external geodata, normalise it into one Rust world model, the
deterministic Rust CPU engine answers solar, shadow, and clear-sky irradiance questions about
that model, and the WebAssembly browser UI renders what the engine already decided.

## Workspace layers (`Cargo.toml`)

```text
crates/provider-osm          Overpass transport trait + OSM building/vegetation parse & validate
crates/provider-overture     Overture buildings parse & validate + OSM cross-refs
crates/provider-cityjson     CityJSON 1.1 / LoD2 3D roof faces + 6th-order Krüger UTM/ETRS89 CRS reprojection
crates/terrain               DEM tile transport trait + decode, bilinear grid, horizon march, fallback
        |
        v  normalised BuildingCandidate (crates/data-model)
crates/analysis/conflate.rs  deterministic union-find dedup + field-level selection + conflicts
        |
        v  normalised world model (crates/data-model)
crates/geometry / solar      pure ENU tangent plane, 3D roof meshes, NREL SPA, Ineichen DNI/DHI, Hay-Davies GTI
        |
        +----------------------------------------------+
        v                                              v
crates/shadow-cpu                            crates/shadow-gpu
authoritative CPU engine: visibility,        f32 storage packer, W3C WebGPU WGSL compute
3D roofs, DEM-draped shadows, SVF,           shader, deterministic f32 WGSL emulator, and
phenology, GTI, PVWatts yield, 2D grid       CPU-vs-GPU numerical parity validator
        |                                              |
        +----------------------+-----------------------+
                               v
crates/analysis              load_scene, import_provider_json, analyze_point,
                             analyze_annual, analyze_spatial_grid (GPU parity + CPU fallback)
                               |
                               v
crates/opensun-web           wasm32-unknown-unknown UI (web-sys + wasm-bindgen + MapLibre GL + WebGPU bridge)
```

Supporting crates:

- `crates/validation` — 629-case `pvlib` SPA verification, `REF-01..REF-16` hand-derived reference
  scenes, `DQ-01..DQ-12` data-quality fixtures, `candidate_invariants`, and metamorphic property tests.
- `crates/xtask` — mechanical verification gates (`check-architecture`, `check-licenses`),
  WASM bundler (`build-web`), static HTTP server (`serve`), and `verify` runner.

## Boundaries and invariants

Dependencies point strictly downward and are enforced mechanically by
`cargo xtask check-architecture`:

| Crate | Allowed internal dependencies | Boundary it defends |
| --- | --- | --- |
| `opensun-data-model` | none | One authoritative world model and GeoJSON trust-boundary validator |
| `opensun-solar` | none | NREL SPA solar position, orbital distance, Kasten-Young air mass, Ineichen-Perez DNI/GHI/DHI, Hay-Davies GTI, PVWatts v5 yield & surface incidence |
| `opensun-geometry` | none | WGS84 ECEF tangent-plane ENU frame, polygon-with-holes, 3D LoD2 roof triangulation, ray-vs-prism/roof, planar shadow projection |
| `opensun-provider-osm` | `data-model` | Overpass query/transport boundary and OSM tag/height/multipolygon/vegetation parsing |
| `opensun-provider-overture` | `data-model` | Overture GERS ids, `sources[]` cross-references, and FeatureCollection/row parsing |
| `opensun-provider-cityjson` | `data-model` | CityJSON quantised vertex grid, 6th-order Krüger UTM/ETRS89 CRS reprojection, LoD selection, and 3D semantic surfaces |
| `opensun-terrain` | `data-model`, `geometry` | Terrarium/Mapbox DEM decoding, bilinear sampling, curvature-corrected horizon march, DEM fallback |
| `opensun-shadow-cpu` | `data-model`, `geometry`, `solar`, `terrain` | Authoritative deterministic reference engine (visibility, 3D LoD2 roofs, terrain-draped shadows, SVF, phenology, Hay-Davies GTI, PVWatts yield, daily/annual/2D-grid exposure) |
| `opensun-shadow-gpu` | `data-model`, `geometry`, `solar`, `terrain` | Pure-Rust `f32` buffer packer, W3C WebGPU WGSL compute shader, `f32` WGSL reference emulator, and CPU-vs-GPU numerical parity validator |
| `opensun-analysis` | `data-model`, `geometry`, `provider-*`, `shadow-cpu`, `shadow-gpu`, `solar`, `terrain` | Scene loading, static file import & cross-provider conflation, provenance rollup, solar-day, annual & WebGPU/CPU-parity spatial-grid orchestration |
| `opensun-web` | `analysis`, `data-model`, `geometry`, `shadow-cpu`, `solar`, `terrain` | Browser DOM (`web-sys`), MapLibre GL JS + WebGPU interop, user interaction, and `window.__opensun` E2E diagnostics seam |

No core crate may depend on `wasm-bindgen`, `web-sys`, `js-sys`, `tokio`, `reqwest`, or `rand`,
nor read `SystemTime::now` / `Instant::now` (only `opensun-analysis::clock` measures elapsed query
timings, and those timings never affect scientific results). Catch-all module names (`utils.rs`,
`helpers.rs`, `common.rs`, `misc.rs`) and `println!`/`eprintln!`/`dbg!` in shipped library code are
rejected by `cargo xtask check-architecture`.

## Coordinate frames & units
- Geographic boundary: WGS84 lon/lat degrees + ground-relative height (metres).
- Internal geometry: local ENU metric frame anchored at `Scene.origin`, metres.
- Angles: radians internally. Degrees only at UI inputs/strings and external geographic APIs.
- Irradiance / irradiation: `W/m²` instantaneous, `Wh/m²` and `kWh/m²` integrated.
- Time: UTC epoch milliseconds (`f64`) internally.

## Determinism
Ordered `BTreeMap`/`BTreeSet` and explicit sort keys are used throughout all result-affecting paths.
Given the same world model, timestamp, surface orientation, and sampling interval, every query
returns bit-identical results across platforms and input permutations.

## Failure model
Structured `Failure` enum (`MalformedInput`, `ProviderUnavailable`, `UnsupportedCapability`,
`DataLimitation`), never silent swallowing or fabricated geometry.
