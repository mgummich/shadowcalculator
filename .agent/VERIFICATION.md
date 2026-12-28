# Verification

Use the smallest sufficient gate while iterating; use the full relevant gate before handoff.

## Commands

- `cargo xtask check-architecture` (`npm run check:architecture`) — Cargo crate dependency DAG, no WASM/DOM/random/clock in scientific crates, no catch-all `utils.rs`/`helpers.rs`, no stdout noise in shipped libs, E2E black-box boundary.
- `cargo xtask check-licenses` (`npm run check:licenses`) — SPDX copyleft/unknown audit across `Cargo.lock` and `node_modules`, `maplibre-gl/LICENSE.txt` appended-notices check, `pvlib` BSD-3-Clause retention, and `THIRD_PARTY_NOTICES.md` machine sync (`--write`).
- `cargo clippy --workspace --all-targets -- -D warnings` — static analysis, dead code, and unused dependency gate.
- `cargo test --workspace` (`npm test`) — unit, reference (`REF-01..12`), data-quality (`DQ-01..12`), pvlib 629-case, and metamorphic tests.
- `cargo xtask build-web` (`npm run build`) — production `wasm32-unknown-unknown` build + `wasm-bindgen` + MapLibre bundle in `dist/`.
- `npm run verify` — `cargo xtask verify` (architecture + licenses + clippy + workspace tests + web build) + `tsc -p e2e`.
- `npm run test:e2e` — Playwright headless Chromium runtime, visual, and scientific wiring checks (`31` scenarios).
- `npm run verify:full` — `verify` + E2E.

## Risk routing

| Change | Required before handoff |
| --- | --- |
| Pure Rust/domain logic | targeted `cargo test -p <crate>` + `clippy -D warnings` + architecture check |
| Scientific/numerical | targeted + `opensun-validation` reference/metamorphic tests + `clippy` + architecture check |
| Provider/parser | targeted tests incl. malformed/partial inputs + `opensun-validation` candidate invariants |
| Shared crate API | callers/impact check + relevant tests + `npm run verify` |
| Web/WASM UI | `opensun-web` unit tests + `cargo xtask build-web` + Playwright scenario/screenshot |
| E2E/harness | `tsc -p e2e` + targeted Playwright + full scenario run when shared harness changes |
| Dependency/license | `cargo xtask check-licenses --write` + `npm audit` + `npm run verify` |
| Performance claim | correctness gate + reproducible measurement; never infer from timing noise |
| Milestone | `npm run verify:full` + independent Critic review |

## Evidence rules

- Never claim VERIFIED without exact command/result evidence.
- A visual claim needs runtime + inspected screenshot evidence.
- A scientific claim needs numerical/reference evidence.
- A performance claim needs a measurement with method and environment limitations.
- Do not weaken tests or tolerances to get green; fix the cause or document an independently justified contract change.
- Inspect the final diff for unrelated changes, dead exports/imports, stale TODOs and accidental API growth.
