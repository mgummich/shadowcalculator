# Development

## Prerequisites

- **Rust** stable toolchain with `clippy` and the `wasm32-unknown-unknown` target:
  ```sh
  rustup target add wasm32-unknown-unknown
  ```
- **`wasm-bindgen-cli`** matching `Cargo.toml` (`0.2.131`, via `brew install wasm-bindgen` or `cargo install --locked wasm-bindgen-cli --version 0.2.131`).
- **Node.js 22+** (used only for MapLibre's static dist assets and the Playwright headless Chromium E2E harness):
  ```sh
  npm install
  npx playwright install chromium
  ```

## Commands

| What | Command |
| --- | --- |
| Architecture gate | `cargo xtask check-architecture` (`npm run check:architecture`) |
| License & notices gate | `cargo xtask check-licenses` (`cargo xtask check-licenses --write` to sync `THIRD_PARTY_NOTICES.md`) |
| Rust lint gate | `cargo clippy --workspace --all-targets -- -D warnings` + `cargo clippy --package opensun-web --target wasm32-unknown-unknown -- -D warnings` |
| Unit & scientific validation suite | `cargo test --workspace` (`npm test`) |
| Build WASM web bundle (`dist/`) | `cargo xtask build-web` (`npm run build`) |
| Local dev / preview server | `npm run dev` → http://127.0.0.1:5173 |
| Full static + unit gate | `npm run verify` (`cargo xtask verify && tsc -p e2e`) |
| Headless browser E2E gate | `npm run test:e2e` (set `OPENSUN_E2E_PORT=4180` to isolate concurrent runs) |
| Full milestone gate | `npm run verify:full` |

CI (`.github/workflows/pages.yml`) runs `npm run verify` and the full headless Playwright E2E
suite on Ubuntu, uploads `artifacts/` (screenshots + `diagnostics.json`), and deploys `dist/`
to GitHub Pages on `main`.

## URL parameter contract

The app reads its initial state from the query string so any run is reproducible:

| Param | Type | Range | Default | Meaning |
| --- | --- | --- | --- | --- |
| `t` | ISO-8601 instant with explicit offset (`Z` or `±HH:MM`) | parseable | current wall clock | Frozen UTC instant the app renders for. |
| `lat` | degrees, WGS84 | `[-90, 90]` | `48.1372` | Initial map centre latitude. |
| `lon` | degrees, WGS84 | `[-180, 180]` | `11.5756` | Initial map centre longitude. |
| `zoom` | number | `[0, 24]` | `4` | Initial map zoom. |
| `scene` | string | `solar`, `buildings`, `terrain`, `shadows`, `exposure`, `quality` | none | Loads a bundled synthetic scene from `crates/opensun-web/src/verify_scenes.rs`. |

Out-of-range, non-decimal, duplicate, or offset-less values are **rejected, never clamped**,
reported in `[data-testid="param-errors"]` and `diagnostics.paramErrors`.

## What the offline suite does NOT observe

Live Overpass and AWS Terrain Tiles endpoints are not hit by `cargo test` or `npm run test:e2e`;
network failure and success paths are verified deterministically against injected transports and
Playwright route fixtures. To probe live contracts manually on a machine with internet access:

```sh
curl -sS --data 'data=[out:json];way[building](48.1370,11.5748,48.1375,11.5765);out+geom;' \
  https://overpass-api.de/api/interpreter | head -c 400

curl -sS -o /tmp/tile.png https://s3.amazonaws.com/elevation-tiles-prod/terrarium/11/1088/726.png
```
