# OpenSun

Deterministic 3D solar, shadow, Sky View Factor (`SVF`), Global Tilted Irradiance (`GTI`), and PV yield analysis in pure Rust + WebAssembly, with parity-verified WebGPU spatial heatmaps and explicit geodata provenance.

[![CI and Pages](https://github.com/mgummich/shadowcalculator/actions/workflows/ci.yml/badge.svg)](https://github.com/mgummich/shadowcalculator/actions)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Live Demo](https://img.shields.io/badge/demo-GitHub%20Pages-2ea44f)](https://mgummich.github.io/shadowcalculator/)

## Install & Local Quickstart

```sh
git clone https://github.com/mgummich/shadowcalculator.git
cd shadowcalculator
make setup && make dev
```

Or depend on the root `opensun` library façade (or individual workspace crates) in [Cargo.toml](Cargo.toml).

## Minimal Working Example

```rust
use opensun::data_model::{Scene, SceneOrigin};
use opensun::shadow_cpu::{Observer, When, point_sun_visibility, sky_view_factor};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let origin = SceneOrigin { lon: 11.5756, lat: 48.1372 }; // Munich (WGS84)
    let scene = Scene { origin, buildings: vec![], vegetation: vec![], terrain: None };
    let observer = Observer::ground(origin.lon, origin.lat, 1.6);

    let vis = point_sun_visibility(&scene, &observer, When::Timestamp(1_782_040_800_000.0), None)?;
    let svf = sky_view_factor(&scene, &observer, None, None, None)?;
    println!("Sunny: {} | GTI: {:.1} W/m² | SVF: {:.2}", vis.sunny, vis.gti_wm2, svf.svf_horizontal);
    Ok(())
}
```

## Key Features & Differentiators

- **Reference-Grade Solar & Irradiance Physics**: NREL SPA (`<= 0.0005°` vs `pvlib` across `629` cases), Ineichen-Perez clear-sky `DNI`/`GHI`/`DHI`, Hay-Davies (1980) anisotropic `GTI`, hemispherical `SVF`, and NREL PVWatts v5 `kWh/kWp` yield.
- **Surveyed 3D LoD2 Roofs, UTM/ETRS89 CRS & DEM-Draped Shadows**: 6th-order Krüger Transverse Mercator CityJSON reprojection (`< 0.1 mm`), Möller–Trumbore pitched-roof + gable-curtain ray/shadow casting, sloped-DEM shadow draping, and seasonal deciduous canopy phenology.
- **Parity-Gated WebGPU Spatial Heatmaps**: W3C WebGPU WGSL compute shader (`opensun-shadow-gpu`) verified on every run against the authoritative `f64` Rust CPU engine (`validate_gpu_parity`) with automatic CPU fallback.
- **Honest Geodata Provenance**: Multi-provider conflation (CityJSON + Overture + OpenStreetMap + Terrarium DEM) tracks separate footprint, height, and roof confidence tiers without ever upgrading inferred heights to surveyed truth.
- **Zero-`unsafe` Pure-Rust Stack**: `unsafe_code = "forbid"` across the entire workspace, `~1.4 MiB` static WASM bundle, and dynamic ODbL/Terrarium/CityJSON legal attribution.

## Documentation

- [Documentation Hub (`docs/index.md`)](docs/index.md) & [AI Context TOC (`docs/llms.txt`)](docs/llms.txt)
- [5-Minute Getting Started Tutorial](docs/tutorials/getting-started.md)
- [How to Import CityJSON & Overture Geodata](docs/guides/importing-geodata.md)
- [System Architecture](docs/explanation/architecture.md) & [Scientific Validation (`REF-01..16`)](docs/explanation/scientific-validation.md)
- [World Model & Data-Quality Reference](docs/reference/data-model.md) & [Runnable Rust Examples (`examples/`)](examples)

## Contributing & License

Contributions are welcome — see [.github/CONTRIBUTING.md](.github/CONTRIBUTING.md) and [AGENTS.md](AGENTS.md).
Licensed under [Apache-2.0](LICENSE); third-party and geodata notices live in [docs/reference/third-party-notices.md](docs/reference/third-party-notices.md) and [docs/explanation/licensing.md](docs/explanation/licensing.md).
