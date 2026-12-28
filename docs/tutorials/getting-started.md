# Getting Started (5-Minute Quickstart)

Get OpenSun building, verified, and serving interactive 3D solar, shadow, `SVF`, `GTI`, PV yield, and 2D spatial heatmaps locally in under five minutes.

## 1. Prerequisites

- **Rust** stable toolchain (`1.85+`, `edition = "2024"`) with `rustfmt`, `clippy`, and `wasm32-unknown-unknown`.
- **`wasm-bindgen-cli 0.2.131`** (`brew install wasm-bindgen` or `cargo install --locked wasm-bindgen-cli --version 0.2.131`).
- **Node.js 22+** (used only for MapLibre GL static assets and Playwright headless Chromium E2E tests).

## 2. Install & Verify

```sh
make setup
make check
```

`make check` formats-checks, audits the 13-crate dependency DAG (`cargo xtask check-architecture`), audits all Cargo + npm SPDX licenses (`cargo xtask check-licenses`), runs `clippy -D warnings` on both native and `wasm32-unknown-unknown`, typechecks the E2E suite, and executes over 200 Rust unit and scientific reference tests.

## 3. Launch the Interactive Web App

```sh
make dev
```

Open one of the deterministic bundled verification scenes in your browser:

- Mixed height-provenance buildings & spatial heatmap: <http://127.0.0.1:5173/?scene=buildings&t=2026-06-21T10:00:00Z&zoom=17>
- Terrain horizon ridge shading: <http://127.0.0.1:5173/?scene=terrain&t=2026-06-21T16:20:00Z&zoom=17>
- Daily exposure, `SVF`, Hay-Davies `GTI` & PVWatts yield: <http://127.0.0.1:5173/?scene=exposure&t=2026-06-21T11:20:00Z&zoom=17>

See [URL Parameters Reference](../reference/url-parameters.md) for all query-string options.

## 4. Command Reference

| Command | What it does |
| --- | --- |
| `make setup` | Add `wasm32-unknown-unknown`, install npm packages, install Playwright Chromium |
| `make dev` | Build WASM web bundle (`dist/`) and serve locally on port `5173` |
| `make fmt` | Auto-format all Rust crates via `rustfmt` |
| `make lint` | Architecture DAG, SPDX licenses, native + `wasm32` `clippy -D warnings`, E2E `tsc` |
| `make test` | Run all Rust unit, scientific validation (`REF-01..16`), `pvlib`, and integration tests |
| `make check` | Full local CI gate (`fmt --check` + `lint` + `test`) |
| `make build` | Build production `wasm32` + MapLibre bundle in `dist/` |
| `make docs-check` | Run doctests, compile/test `examples/`, build `rustdoc`, and validate Markdown links |
| `npm run test:e2e` | Run all 34 headless Chromium Playwright E2E scenarios (`OPENSUN_E2E_PORT=4185` to override port) |

## 5. Probing Live Upstream Geodata Endpoints (Optional)

Offline tests never hit external networks; transport success and failure paths are verified deterministically against injected mocks. To probe live Overpass or AWS Terrarium tiles manually:

```sh
curl -sS --data 'data=[out:json];way[building](48.1370,11.5748,48.1375,11.5765);out+geom;' \
  https://overpass-api.de/api/interpreter | head -c 400

curl -sS -o /tmp/tile.png https://s3.amazonaws.com/elevation-tiles-prod/terrarium/11/1088/726.png
```
