# Changelog

All notable changes to OpenSun are documented in this file.
Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added
- Standardized Diátaxis `docs/` structure (`tutorials/`, `guides/`, `reference/`, `explanation/`, `adr/`, `assets/`, `llms.txt`), dual-theme `<picture>` SVG brand & architecture hero in `README.md`, root `opensun` Rust library façade (`src/lib.rs`), runnable `examples/`, Cargo `benches/`, black-box Rust integration `tests/`, `.github/` governance templates, and `justfile` developer interface.

## [0.1.0] - 2026-12-28

### Added
- **Pure-Rust + WebAssembly Architecture**: 13-crate Cargo workspace (`opensun-solar`, `opensun-geometry`, `opensun-data-model`, `opensun-terrain`, `opensun-provider-{osm,overture,cityjson}`, `opensun-shadow-cpu`, `opensun-shadow-gpu`, `opensun-analysis`, `opensun-validation`, `opensun-web`, `xtask`) with `0` `unsafe` blocks.
- **NREL SPA & Clear-Sky Radiation**: Sub-`0.0005°` solar position verified against `629` `pvlib` 0.15.2 reference cases, Ineichen-Perez (2002) pressure-corrected `DNI`/`GHI`/`DHI`, Hay & Davies (1980) anisotropic Global Tilted Irradiance (`GTI`), hemispherical Sky View Factor (`SVF`), and NREL PVWatts v5 specific yield (`kWh/kWp`).
- **3D LoD2 Roofs, Geodetic UTM/ETRS89 CRS & Terrain-Draped Shadows**: Closed-form 6th-order Krüger Transverse Mercator reprojection (`EPSG:25828..=25838`, `32601..=32660`, `32701..=32760`), surveyed 3D pitched roof triangulation & Möller–Trumbore ray/shadow casting, sloped-DEM shadow draping, and deciduous canopy phenology.
- **2D Spatial Solar Grids & W3C WebGPU Parity**: Deterministic `spatial_exposure_grid` (`<= 4096` cells) with optional W3C WebGPU WGSL compute acceleration (`opensun-shadow-gpu`) validated on every run against the `f64` CPU reference (`validate_gpu_parity`) with automatic CPU fallback.
