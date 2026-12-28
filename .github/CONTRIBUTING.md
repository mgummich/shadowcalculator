# Contributing to OpenSun

## Quick Setup (3 Commands)

Requires **Rust stable** (`rustup`), **`wasm-bindgen-cli 0.2.131`**, and **Node.js 22+**.

```sh
make setup
make check
make dev
```

Open http://127.0.0.1:5173 (or http://127.0.0.1:5173/?scene=buildings&t=2026-06-21T10:00:00Z).

## Developer Commands

| Command | Purpose |
| --- | --- |
| `make fmt` | Format all Rust crates with `rustfmt` |
| `make lint` | Architecture DAG, SPDX licenses, `clippy -D warnings` (native + `wasm32`), and E2E `tsc` |
| `make test` | Run all unit, scientific reference (`REF-01..16`), `pvlib`, and integration tests |
| `make check` | Full local CI gate (`fmt --check` + `lint` + `test`) |
| `make docs-check` | Run doctests, compile/test `examples/`, build `rustdoc`, and validate Markdown links |
| `make build` | Build production `wasm32` + MapLibre bundle in `dist/` |
| `npm run test:e2e` | Run all 34 headless Chromium Playwright E2E scenarios |

## Pull Request Checklist

1. **Deterministic CPU truth**: Never derive scientific results from pixels, camera state, or unverified GPU output (`opensun-shadow-cpu` is authoritative; `opensun-shadow-gpu` must pass `validate_gpu_parity` with CPU fallback).
2. **Boundaries & provenance**: Validate external inputs once at provider/router boundaries and preserve `DataQualityResult` assumptions instead of fabricating surveyed geometry.
3. **Licensing**: No copyleft (`GPL`/`LGPL`/`AGPL`/`SSPL`) dependencies in core. If dependencies change, run `cargo xtask check-licenses --write`.
4. **Verification**: Run `make check` and `make docs-check` (plus `npm run test:e2e` for UI/WASM changes) before opening a PR against `main`.
