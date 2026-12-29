# ADR-0001: Pure-Rust Domain Workspace, Deterministic `f64` CPU Reference, and Parity-Gated WebGPU

- **Status**: Accepted
- **Date**: 2026-12-28

## Context

OpenSun computes solar geometry, 3D building/terrain shadows, Sky View Factor (`SVF`), Global Tilted Irradiance (`GTI`), PV yield, and 2D spatial exposure grids directly in the browser under Apache-2.0. Earlier JavaScript/TypeScript stacks carried large transitive npm dependency trees, `f64`/`f32` browser drift risks, and tempting pixel/WebGL shortcuts that violate scientific reproducibility.

## Decision

1. **100% Pure-Rust Workspace (`Cargo.toml`, `edition = "2024"`, `unsafe_code = "forbid"`)**: Implement all domain math, geodata providers, conflation, validation gates (`xtask`), and the `wasm32-unknown-unknown` UI (`opensun-web`) in Rust with minimal dependencies (`serde`, `serde_json`, `wasm-bindgen`, `web-sys`), retaining Node.js solely for static `maplibre-gl` assets and black-box Playwright E2E tests.
2. **Mechanical Downward Crate DAG**: Partition domain boundaries across dedicated crates (`data-model`, `solar`, `geometry`, `terrain`, `provider-*`, `shadow-cpu`, `shadow-gpu`, `analysis`, `opensun-web`), audited on every check by `cargo xtask check-architecture` (banning `web-sys`, `rand`, unordered hash maps, and wall-clock reads in scientific crates).
3. **`f64` CPU Reference Authority + Parity-Gated `f32` WebGPU**: `opensun-shadow-cpu` (`f64`, ordered `BTreeMap`/`BTreeSet`) is the sole scientific source of truth. `opensun-shadow-gpu` (W3C WebGPU WGSL `@workgroup_size(64)`) is optional acceleration only: `analyze_spatial_grid` validates every GPU run against `opensun-shadow-cpu` via `validate_gpu_parity` (`GpuParityTolerance`) and falls back automatically to deterministic CPU output on any unavailability, device error, or tolerance breach.

## Consequences

- **Positive**: Bit-identical deterministic results across native tests and WASM; `< 0.0005°` SPA agreement with `pvlib` (`629` cases); `0` `unsafe` blocks; `0` npm runtime framework vulnerabilities; `1488.5 KiB` self-contained WASM bundle deployable to static GitHub Pages.
- **Trade-offs**: Requires `wasm32-unknown-unknown` + pinned `wasm-bindgen-cli 0.2.131` for web builds, and dual CPU+GPU evaluation when verifying live WebGPU parity on spatial grids (`<= 4,096` cells).
