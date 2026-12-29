# Troubleshooting

Common setup, WebAssembly, Playwright E2E, and geodata diagnostics.

## `wasm-bindgen` Version Mismatch During `just build`

**Symptom**: `it looks like the Rust project used to create this Wasm file was linked against version of wasm-bindgen that uses a different bindgen format`

**Fix**: `Cargo.toml` pins `wasm-bindgen = "=0.2.131"`. Install matching `wasm-bindgen-cli`:

```sh
cargo install --locked wasm-bindgen-cli --version 0.2.131
```

## `wasm32-unknown-unknown` Target Missing (`error[E0463]: can't find crate for core`)

**Symptom**: `cargo clippy --target wasm32-unknown-unknown` reports missing `core`.

**Fix**: Add the WASM target to your active `rustup` toolchain (and ensure `rustup`'s `cargo`/`rustc` precede any standalone Homebrew `rust` binary on `PATH`; `justfile` handles `/opt/homebrew/opt/rustup/bin` automatically):

```sh
rustup target add wasm32-unknown-unknown
```

## Port `4173` Already in Use When Running Playwright E2E

**Symptom**: `Error: http://127.0.0.1:4173 is already used`

**Fix**: Pass an isolated port via `OPENSUN_E2E_PORT`:

```sh
OPENSUN_E2E_PORT=4185 npm run test:e2e
```

## CityJSON Import Fails with `unsupported-capability` or `malformed-input`

- **`unsupported-capability` on `referenceSystem`**: OpenSun supports geographic WGS84 (`EPSG:4326`, `EPSG:4979`, `CRS84`), ETRS89 UTM (`EPSG:25828..=25838`), and WGS84 UTM (`EPSG:32601..=32660`, `EPSG:32701..=32760`). Reproject national grids (e.g., `EPSG:27700`, `EPSG:7415`) to `EPSG:4326` or UTM with `cjio` / `GDAL` before importing.
- **`malformed-input` on file size or coordinates**: Browser uploads exceeding `64 MiB` or UTM vertices outside `[100_000, 900_000] m` Easting / `[0, 10_000_000] m` Northing are rejected at the boundary. Crop the CityJSON tile to your study district (`< 10 km`).

## Spatial Solar Heatmap Reports `Compute backend: cpu` Instead of `webgpu`

In headless Chromium or browsers without a hardware WebGPU adapter (`navigator.gpu` absent), or whenever `f32` GPU output exceeds `GpuParityTolerance` against `opensun-shadow-cpu`, OpenSun automatically falls back to the authoritative `f64` Rust CPU reference engine and records the fallback reason on `SpatialGridAnalysis.gpu_fallback_reason`. Scientific outputs remain exact.
