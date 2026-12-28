# Verification, Error Handling & Engineering Workflow

Operational guide for contributors and autonomous agents working on OpenSun. Canonical commands live in [Getting Started](../tutorials/getting-started.md).

## 1. Priority Order

`correctness -> scientific validity -> determinism -> verification -> simplicity -> robustness -> maintainability -> measured performance -> visual quality -> minimal dependencies`.

Smallest correct change wins. Every abstraction must remove more complexity than it adds.

## 2. Risk-Routed Verification Gates

| Change Scope | Required Verification Before Merge |
| --- | --- |
| Pure Rust / domain logic | Targeted `cargo test -p <crate>` + `make lint` |
| Scientific / numerical | Targeted tests + `cargo test -p opensun-validation` (`REF-01..16`, `pvlib`) + `make lint` |
| Provider / parser | Malformed & partial input unit tests + `opensun-validation` candidate invariants |
| Shared crate API | Call-site impact check + `make check` + `make docs-check` |
| WebAssembly UI (`opensun-web`) | `opensun-web` unit tests + `make build` + targeted/full Playwright E2E + inspected screenshot |
| Dependency / license | `cargo xtask check-licenses --write` + `npm audit` + `make check` |
| Milestone | `make check` + `make docs-check` + `npm run test:e2e` (`34/34`) + independent Critic review |

### Evidence Rules
- Never claim `VERIFIED` without exact command and result evidence (`IMPLEMENTED != VERIFIED`).
- Never relax tolerances (`0.0005°` `pvlib` SPA, `1e-6 m` / `1e-9 h` reference bounds, `GpuParityTolerance`) to force green tests.
- Visual/UI changes require runtime execution plus inspected Playwright screenshot artifacts.

## 3. Validation & Error Ownership

Validate external data once at the boundary where untrusted input enters:
- `crates/provider-osm` — Overpass JSON, OSM tags, multipolygons, vegetation
- `crates/provider-overture` — Overture GeoJSON FeatureCollections/rows, GERS cross-refs
- `crates/provider-cityjson` — CityJSON quantised vertices, UTM/ETRS89 CRS bounds, LoD surfaces
- `crates/terrain` — Terrarium/Mapbox PNG DEM tiles
- `crates/data-model` — Raw GeoJSON obstacles (`validate.rs`)
- `crates/opensun-web/src/params.rs` — URL query parameters

Downstream core crates trust normalized world-model types and enforce internal geometric/physical invariants only.

### Error vs Data-Quality Flow
- **Operational/input failures** use `Failure` (`MalformedInput`, `ProviderUnavailable`, `UnsupportedCapability`): bad individual features are rejected with a structured failure while valid sibling features continue; WebGPU failures or parity breaches fall back cleanly to deterministic CPU (`opensun-shadow-cpu`).
- **Uncertain but usable geodata** is NOT an error: normalize it, attach `DataQualityResult` (`level`, `issues`, `sources`, `assumptions`) or `Failure::DataLimitation`, and surface limitations to the user without upgrading inferred geometry to surveyed/authoritative.

## 4. Subagent Task Contract (Multi-Agent Work)

When fanning out separable work across subagents, ensure non-overlapping file ownership (`INVESTIGATOR`, `BUILDER`, `INTEGRATOR`, `CRITIC`):

```text
ID: <stable task id>
Goal: <one concrete deliverable>
Role: INVESTIGATOR | BUILDER | INTEGRATOR | CRITIC
Owned paths: <exact files/folders; no overlapping writers>
Contract: <invariants that must remain true>
Verify: <exact narrow command(s)>
Return: STATUS | FILES | EVIDENCE | RISKS
```
