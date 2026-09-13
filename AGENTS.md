# OpenSun — Permanent Agent Rules

Open-source solar/shadow analysis for the web. Apache-2.0 original code.

## Priority order
correctness > scientific validity > determinism > simplicity > robustness >
readability > maintainability > measured performance > visual quality.

## Hard invariants
- Scientific packages (`solar`, `geometry`, `terrain`, `vegetation`, `shadow-*`,
  `analysis`, `data-model`, `provider-*`) MUST NOT import React, DOM APIs,
  MapLibre, or depend on camera/visibility state. They are pure TS + Node-testable.
- The renderer consumes scientific results; it never defines them.
- CPU engine is authoritative. Any GPU path must match CPU numerically and must
  have a CPU fallback.
- Units: metres, radians internally, UTC internally, WGS84 at geographic
  boundaries, local ENU metric frame for geometry. Degrees only at UI/API edges.
- Never present inferred data as surveyed. `heightQuality` and provider/source
  travel with every obstacle to the UI.
- Never silently swallow an error. Never fabricate geometry, metrics, or accuracy.
- Sampling interval is part of every temporal result and must be displayed.

## Repository shape
```
apps/web                 React + Vite + MapLibre shell (only place with DOM)
packages/data-model      world model types + validation at trust boundaries
packages/solar           sun position (NREL SPA-grade), validated vs pvlib
packages/geometry        ENU projection, polygons, ray/segment intersection
packages/terrain         DEM decode, elevation sampling, horizon march
packages/provider-osm    Overpass transport (separate) + OSM parsing (pure)
packages/shadow-cpu      instantaneous shadows, point visibility, exposure
packages/analysis        temporal queries built on shadow-cpu
packages/map-maplibre    MapLibre adapters (may touch MapLibre, not React)
validation/              pvlib reference data, reference scenes, golden images
docs/                    canonical docs only
```
Do not create a package without a real boundary. Empty/symmetric packages are a defect.

## Code discipline
- Before adding a class/wrapper/service/manager/factory/registry/cache/worker/
  dependency, state what measured complexity or bottleneck it removes. Weak
  answer = do not add.
- Prefer function, plain object, discriminated union, direct dependency.
- No `utils.ts` / `helpers.ts` / `common.ts` / `misc.ts`. Local helpers stay local.
- Minimise exports. Delete obsolete APIs and update all callers; no shims.
- Validate at trust boundaries only (external data, user input, persisted data,
  worker messages). After normalisation, trust internal data.
- Not all duplication deserves an abstraction.

## Verification
- `IMPLEMENTED != VERIFIED`. Only `VERIFIED` in STATE.md counts as done.
- Visual claim requires an inspected screenshot. Scientific claim requires an
  independent numerical test. Performance claim requires a measurement.
- Define tolerances before tuning. Never weaken a reference test to make an
  implementation pass.
- Commands: `npm run typecheck`, `npm test`, `npm run test:e2e`.

## Licensing
- Original code Apache-2.0. Track every dependency and every ported source in
  `THIRD_PARTY_NOTICES.md` / `docs/LICENSING.md`.
- SunLife (MIT): UNVERIFIED upstream — no repository or LICENSE file located.
  Treat as no-port until someone records a URL. See docs/LICENSING.md.
- pvlib-python (BSD-3-Clause): validation/reference data allowed, with notice
  retention. Anything derived from pvlib source must carry the BSD-3-Clause notice.
- perliedman/shadow-mapper (ISC): comparison/reference allowed.
- SOLWEIG (GPL-3.0): study and external interop only. Never copy GPL code into core.
- ShadeMap / mapbox-gl-shadow-simulator (UNLICENSED, all rights reserved — not
  the Unlicense): behaviour/architecture reference only, no code.
- Shadowmap: product/UX reference only.
- Data licences (ODbL for OSM, DEM terms) are tracked separately from software.

## Agent protocol
- Roles: INVESTIGATOR (read-only), BUILDER (one owned folder), REVIEWER
  (PASS/FAIL + ranked defects, no edits), INTEGRATOR (root/shared files, STATE.md).
- No overlapping write ownership. Builders never edit another builder's folder.
- Shared/root changes go through the Integrator.
- Subagent prompts carry only: task ID, objective, owned files, contract,
  relevant excerpts, verification command, output format.
- Subagent reply format: `RESULT / FILES / TESTS / FACTS / ISSUES / CORE_CHANGE_REQUESTS`.
- Review pass bar: score >= 8.5, zero console errors, tests pass, tolerances pass.
  Max 4 review rounds, then the Integrator investigates root cause.

## Session memory
A fresh agent resumes from `AGENTS.md` + `STATE.md` + relevant source/tests only.
Never require conversation history. Keep `STATE.md` tiny and factual.
