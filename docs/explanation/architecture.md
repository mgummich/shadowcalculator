# OpenSun Architecture

## One sentence
Providers fetch or import external geodata, normalise it into one Rust world model, the
deterministic Rust CPU engine answers solar, shadow, and clear-sky irradiance questions about
that model, and the WebAssembly browser UI renders what the engine already decided.

## Workspace layers (`Cargo.toml`)

```mermaid
flowchart TD
    OSM["crates/provider-osm (Overpass OSM + vegetation)"] --> DM["crates/data-model (Authoritative WGS84 World Model & Quality)"]
    OV["crates/provider-overture (Overture GERS + cross-refs)"] --> DM
    CJ["crates/provider-cityjson (CityJSON LoD2 3D roofs + Krüger UTM/ETRS89)"] --> DM
    TER["crates/terrain (Terrarium/Mapbox DEM + horizon march)"] --> DM
    DM --> GEOM["crates/geometry (WGS84 <-> ENU, 3D roof meshes, rays, shadows)"]
    SOL["crates/solar (NREL SPA, Ineichen DNI/DHI, Hay-Davies GTI, PVWatts)"] --> CPU
    GEOM --> CPU["crates/shadow-cpu (Authoritative f64 CPU Reference Engine)"]
    TER --> CPU
    SOL --> GPU["crates/shadow-gpu (f32 Buffer Packer, W3C WebGPU WGSL, Parity Validator)"]
    GEOM --> GPU
    TER --> GPU
    CPU --> ANA["crates/analysis (Conflation, Daily/Annual/Grid Orchestration + CPU Fallback)"]
    GPU --> ANA
    ANA --> LIB["src/lib.rs (Root opensun Public Rust Façade)"]
    ANA --> WEB["crates/opensun-web (wasm32 UI, MapLibre GL + WebGPU Bridge)"]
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
| `opensun` (`src/lib.rs`) | `analysis`, `data-model`, `geometry`, `provider-*`, `shadow-cpu`, `shadow-gpu`, `solar`, `terrain` | Curated root library façade re-exporting public domain, provider, engine, and orchestration modules (excluding `opensun-web`, `opensun-validation`, and `xtask`) |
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
