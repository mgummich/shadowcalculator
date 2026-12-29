<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/mgummich/shadowcalculator/main/docs/assets/logo-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="https://raw.githubusercontent.com/mgummich/shadowcalculator/main/docs/assets/logo-light.svg">
  <img alt="OpenSun" src="https://raw.githubusercontent.com/mgummich/shadowcalculator/main/docs/assets/logo-light.svg" width="340" height="68">
</picture>

Deterministic 3D solar, shadow, Sky View Factor (`SVF`), Global Tilted Irradiance (`GTI`), and PV yield engine in pure Rust + WebAssembly, with parity-verified WebGPU spatial heatmaps and explicit geodata provenance.

[![CI](https://img.shields.io/github/actions/workflow/status/mgummich/shadowcalculator/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/mgummich/shadowcalculator/actions)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-2563eb?style=flat-square)](LICENSE)
[![Rust 2024](https://img.shields.io/badge/rust-2024%20%7C%20forbid(unsafe)-dea584?style=flat-square)](Cargo.toml)
[![Live Demo](https://img.shields.io/badge/live%20demo-GitHub%20Pages-16a34a?style=flat-square)](https://mgummich.github.io/shadowcalculator/)

[Quickstart](#quick-install) · [Live Demo](https://mgummich.github.io/shadowcalculator/) · [Docs](docs/index.md) · [Examples](examples/) · [Changelog](CHANGELOG.md)

<br>

<img src="https://raw.githubusercontent.com/mgummich/shadowcalculator/main/docs/assets/hero-preview.svg" alt="OpenSun 3D LoD2 shadow, DEM horizon, SVF, Hay-Davies GTI, and parity-gated WebGPU spatial heatmap pipeline" width="840">

</div>

## Quick Install

```sh
git clone https://github.com/mgummich/shadowcalculator.git && cd shadowcalculator && just setup && just dev
```

> [!TIP]
> Explore instantly in the browser at [mgummich.github.io/shadowcalculator](https://mgummich.github.io/shadowcalculator/?scene=buildings&t=2026-06-21T10:00:00Z&zoom=17), or depend directly on the root `opensun` library façade in [Cargo.toml](Cargo.toml).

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

## Key Features

- **Reference-Grade Solar, Climate & Irradiance Physics**: NREL SPA (`<= 0.0005°` vs `pvlib` across `629` cases), Ineichen-Perez clear-sky `DNI`/`GHI`/`DHI`, EU JRC PVGIS / TMY monthly weather calibration, Hay-Davies (1980) anisotropic `GTI`, hemispherical `SVF`, topocentric sun-path solstice arcs, and NREL PVWatts v5 `kWh/kWp` yield.
- **3D LoD2 Roof & Facade Solar Studio + Digital Twin Sandbox**: 6th-order Krüger UTM/ETRS89 CityJSON reprojection (`< 0.1 mm`), WebGL 3D roof/wall solar potential heatmaps, interactive height/demolition/new-building/tree sandbox, Wavefront `.obj` 3D massing import, and Canopy Height Model (`CHM`) derived tree cover.
- **Street 3D Basemap, Terrain Relief & Parity-Gated WebGPU**: Switchable MapLibre / OpenFreeMap Street 3D basemap, 3D Terrarium relief mesh, viewport auto-streaming (`zoom >= 15`), address geocoding, and W3C WebGPU WGSL spatial heatmaps parity-checked against `f64` Rust CPU (`validate_gpu_parity`).
- **Honest Geodata Provenance**: Multi-provider conflation (CityJSON + Overture + OpenStreetMap + Terrarium DEM) tracks separate footprint, height, and roof confidence tiers without ever upgrading inferred heights to surveyed truth.
- **Zero-`unsafe` Pure-Rust Stack**: `unsafe_code = "forbid"` across all workspace crates, `~1.45 MiB` static WASM bundle, and dynamic ODbL/Terrarium/CityJSON legal attribution.

<details>
<summary><strong>Workspace Crate Map (Root Façade + 13 Domain Crates)</strong></summary>

| Path | Responsibility |
| --- | --- |
| `src/lib.rs` (`opensun`) | Curated public Rust library façade re-exporting domain crates and providers |
| `crates/data-model` | Authoritative WGS84 world model, `DataQualityResult`, `Failure`, GeoJSON validator |
| `crates/solar` | NREL SPA, orbital distance, Ineichen-Perez clear-sky, Hay-Davies `GTI`, PVWatts v5 |
| `crates/geometry` | WGS84 <-> local metric ENU, polygons-with-holes, 3D LoD2 roof meshes, Möller–Trumbore rays |
| `crates/terrain` | Terrarium/Mapbox DEM decoding, bilinear tile grid, curvature/refraction horizon march |
| `crates/provider-{osm,overture,cityjson}` | Untrusted external geodata parsers and 6th-order Krüger UTM/ETRS89 reprojection |
| `crates/shadow-cpu` | Deterministic `f64` reference engine (BVH visibility, 3D roofs, DEM draping, `SVF`, `GTI`, grids) |
| `crates/shadow-gpu` | Private `f32` buffer packer, W3C WebGPU WGSL shader, `f32` emulator, `validate_gpu_parity` |
| `crates/analysis` | Multi-provider union-find conflation, scene import, and parity-gated GPU/CPU orchestration |
| `crates/opensun-web` | `wasm32-unknown-unknown` UI (`web-sys`), thin JS MapLibre/WebGPU bridge, `window.__opensun` seam |
| `crates/validation` & `crates/xtask` | `629`-case `pvlib` suite, `REF-01..16`, `DQ-01..12`, DAG & SPDX audits, WASM bundler |

</details>

## Documentation & Examples

- [Documentation Hub (`docs/index.md`)](docs/index.md) & [AI Context TOC (`docs/llms.txt`)](docs/llms.txt)
- [5-Minute Getting Started Tutorial](docs/tutorials/getting-started.md) & [Runnable Rust Examples (`examples/`)](examples/)
- [How to Import CityJSON & Overture Geodata](docs/guides/importing-geodata.md) & [Troubleshooting](docs/guides/troubleshooting.md)
- [System Architecture & Mermaid Data Flow](docs/explanation/architecture.md) & [Architecture Decision Records (`docs/adr/`)](docs/adr/)
- [Scientific Validation (`REF-01..16`)](docs/explanation/scientific-validation.md) & [World Model Reference](docs/reference/data-model.md)

## Contributing & License

Contributions are welcome — see [.github/CONTRIBUTING.md](.github/CONTRIBUTING.md) and [AGENTS.md](AGENTS.md).
Licensed under [Apache-2.0](LICENSE); third-party and geodata notices live in [docs/reference/third-party-notices.md](docs/reference/third-party-notices.md) and [docs/explanation/licensing.md](docs/explanation/licensing.md).
