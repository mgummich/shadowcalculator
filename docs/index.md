# OpenSun Documentation

Documentation for **OpenSun** is organized following the [Diátaxis](https://diataxis.fr/) framework. AI agents can also consume the curated index at [llms.txt](llms.txt).

## Tutorials (Learning-Oriented)

- [Getting Started (5-Minute Quickstart)](tutorials/getting-started.md) — Install prerequisites, run `make check`, and launch interactive 3D shadow, `SVF`, `GTI`, and spatial heatmap scenes locally.
- [Runnable Rust Example (`examples/solar_shadow_gti.rs`)](../examples/solar_shadow_gti.rs) — End-to-end Rust program importing `EPSG:25832` LoD2 CityJSON and evaluating NREL SPA sun position, 3D shadow visibility, `SVF`, Hay-Davies `GTI`, and NREL PVWatts v5 yield.

## How-To Guides (Task-Oriented)

- [How to Import CityJSON, Overture & Overpass Geodata](guides/importing-geodata.md) — Conflate local LoD2 CityJSON (`EPSG:4326`, `ETRS89` / `WGS84` UTM) and Overture GeoJSON extracts.
- [Verification, Error Handling & Engineering Workflow](guides/verification-and-workflow.md) — Risk-routed verification gates, boundary validation rules, and multi-agent task contracts.
- [Troubleshooting](guides/troubleshooting.md) — Resolve `wasm-bindgen` pin mismatches, port conflicts, CRS errors, and headless WebGPU fallback.

## Reference (Information-Oriented)

- [World Model & Data-Quality Reference](reference/data-model.md) — Authoritative Rust schemas, `HeightMethod` tiers, multi-provider conflation rules, 3D LoD2 roofs, `SVF`/`GTI`/PVWatts, and 2D spatial grids.
- [URL Parameters Reference](reference/url-parameters.md) — Reproducible permalink query-string contract (`t`, `lat`, `lon`, `zoom`, `scene`).
- [Third-Party Notices](reference/third-party-notices.md) — Machine-audited SPDX inventory (`Cargo.lock`, `node_modules`) and `pvlib-python` BSD-3-Clause notice.
- [Project Execution State](reference/project-state.md) — Verified milestone baseline, test metrics, and known physical assumptions.
- **Rust API Reference**: Generate locally via `cargo doc --no-deps --open`.

## Explanation (Understanding-Oriented)

- [System Architecture](explanation/architecture.md) — Crate dependency DAG, Mermaid data-flow diagram, coordinate frames, and determinism invariants.
- [Scientific Validation & Tolerances](explanation/scientific-validation.md) — NREL SPA vs `pvlib` (`629` cases, `<= 0.0005°`), `REF-01..REF-16` physical benchmarks, and surfaced limitations.
- [Licensing & Geodata Obligations](explanation/licensing.md) — Apache-2.0 software licence vs ODbL, AWS Terrain Tiles, and municipal CityJSON dataset obligations.

## Architecture Decision Records (`adr/`)

- [ADR-0000: Template](adr/0000-template.md)
- [ADR-0001: Pure-Rust Domain Workspace, Deterministic `f64` CPU Reference, and Parity-Gated WebGPU](adr/0001-current-architecture.md)
