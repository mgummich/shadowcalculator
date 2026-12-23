# OpenSun State

Status: Milestone 1 (Phase 1) PASS and still green. Phase 2 (Data Quality) is
IMPLEMENTED, VERIFIED and through two critique rounds (first FAIL with 11
defects, second FAIL with one half-fix; both closed and pinned). No phase-2 work
remains open. Phase 2 is MERGED to `main` as `7a630aa` (PR #2, 2026-12-23) and
deployed to GitHub Pages. Next action: plan Phase 3.

## Phase 2 scope delivered

| ID | State | Owner | Files | Evidence |
| --- | --- | --- | --- | --- |
| P2-CONTRACT | DONE | integrator | packages/data-model/src/{quality,candidate,types,validate}.ts | tsc clean; additive; Phase 1 types kept |
| P2-OVERTURE | DONE | builder | packages/provider-overture | 13 tests |
| P2-CITYJSON | DONE | builder | packages/provider-cityjson | 10 tests; projected CRS rejected by policy |
| P2-TERRAIN | DONE | builder + integrator | packages/terrain | 49 tests |
| P2-OSM | DONE | builder | packages/provider-osm (+height.ts, vegetation.ts) | 54 tests + 3 prototype-key guard (see `## Post-merge fix`) |
| P2-CONFLATE | DONE | integrator | packages/analysis/src/{conflate,footprint-overlap}.ts | 19 tests |
| P2-LOADSCENE | DONE | integrator | packages/analysis/src/scene-load.ts | 15 tests incl. per-provider rejection attribution |
| P2-FIXTURES | DONE | builder | validation/data-quality | DQ-01..DQ-12 |
| P2-UI | DONE | builder + integrator | apps/web/src, e2e/quality.spec.ts | 26 e2e scenarios; screenshots INSPECTED |
| P2-LIC | DONE | integrator | docs/LICENSING.md | 141 package dirs scanned, 0 copyleft/unknown |
| P2-CRIT | FAIL then fixed | critic (subagent; see Models) | — | critique report in this file's history |
| P2-SIMP | DONE | integrator | — | see `## Simplification sweep` |

## Gate (measured 2026-10-21, current tree)

Types: `npx tsc -b && npx tsc -p e2e && npx tsc -p validation` — clean. All three
  projects are in `npm run typecheck`, and CI runs it.
Tests: `npx vitest run` — 45 files, 421 tests pass (418 + 3 from the post-merge
  fix, re-run 2026-12-23). No Phase 1 test case was
  deleted (`git diff -U0 -- '*.test.ts' | grep -E '^-.*\bit\('` is empty), so
  every Phase 1 case still passes; the Phase 1 baseline was 28 files / 311.
Build: `npm run build` — succeeds.
E2E: `npm run test:e2e` — 26/26 pass (1.9 m), including the 7 quality scenarios.
  CI now runs the same suite headless and uploads `artifacts/` on every run.
  Screenshots INSPECTED, not just produced: quality-inspector-height,
  quality-inspector-conflict, quality-inspector-roof, quality-overlay,
  quality-legend-tiers, quality-terrain-provenance, quality-failure-dem-abort,
  verify-terrain, verify-shadows, accessibility-360. Evidence that the overlay
  really renders: overlay-on differs from overlay-off by 27 454 px over the five
  roofs, and shows the A/D/C/I caps. Evidence for the new `derived` tier: the
  `?scene=quality` fixture's CityJSON LoD1 building paints purple
  (`#805ad5`), not the fallback "Default (unknown)" red.
Licences: 141 node_modules package dirs scanned, 0 copyleft / unknown /
  UNLICENSED (102 MIT, 16 Apache-2.0, 15 ISC, 6 BSD, 1 MIT-or-Apache-2.0, 1
  CC-BY-4.0 = caniuse-lite, already recorded in THIRD_PARTY_NOTICES.md). NO new
  third-party dependency in Phase 2 — the only package-lock additions are the
  two new workspace packages; all four providers are dependency-free TypeScript.
Perf: re-measured this tree (see `## Performance`).

## Post-merge fix (2026-12-23)

Automated security review of PR #2 found `BUILDING_TYPE_HEIGHT_M[type]` in
`packages/provider-osm/src/height.ts` resolved `building=constructor` (also
`toString`, `__proto__`) to an `Object.prototype` member, i.e. a non-numeric
inferred height. Fixed with an `Object.hasOwn` lookup; pinned by an `it.each` in
`parse.test.ts` that fails without the fix. Other constant-map lookups in the
providers are keyed by typed unions, not raw tags.

CI on GitHub (`CI and Pages`), all success: PR run `51298116327` (3m18s), PR run
with the fix `51299055548` (2m55s), `main` run `51299443857` (build + deploy,
4m28s). First time the headless e2e suite ran in CI. `main` has no required
status checks, so `gh pr merge --auto` merged before the last PR run finished; it
passed afterwards.

## Phase 2 architecture

Pipeline, documented in `docs/DATA_MODEL.md` (Phase 2 section):

```
raw provider data -> validate -> BuildingCandidate -> identity/dedup
  -> field-level selection -> BuildingObstacle
```

- `packages/data-model/src/quality.ts` — `DataQualityLevel/Issue/Result`,
  `DataSourceRef`, `HeightMethod` + `HEIGHT_METHOD_RANK`/`HEIGHT_METHOD_LEVEL`,
  `HeightResult`, `RoofResult`, `BuildingQuality`, `VegetationQuality`,
  `SourceConflict`, `ROOF_SHAPE_NAMES`/`isRoofShape` (one exhaustive map, so the
  providers' roof-shape whitelists cannot drift from the union).
  No global confidence score anywhere.
- `packages/data-model/src/candidate.ts` — `BuildingCandidate`, `CrossRef`.
- `packages/analysis/src/conflate.ts` — union-find dedup (cross-reference pass
  first, then geometry), field-level selection, conflict recording, metrics.
- `packages/analysis/src/footprint-overlap.ts` — sampled IoU over the
  bounding-box intersection + exact shoelace areas in the scene ENU frame.
- `BuildingObstacle` gained OPTIONAL `quality`, `heightMethod`, `roof`,
  `conflicts`, `mergedFrom`; `VegetationObstacle` gained OPTIONAL `kind`,
  `crownDiameterMetres`, `leafType`, `quality`. `heightQuality` is unchanged in
  position (still mandatory) and gained one value, `derived` (see below).
- `TerrainRef` gained MANDATORY `model: "DTM" | "DSM" | "unknown"` plus optional
  `verticalDatum`, `version`, `quality`.

## Durable decisions (Phase 2)

- A provider NEVER applies the fallback height. A candidate with no known height
  has `height: undefined`; the single blanket default is applied once, during
  selection.
- `HEIGHT_METHOD_LEVEL` is the authority for what level a method may claim.
  Providers may not hand-pick a level.
- **`authoritative-lod` is an assumption, and the value says so.** CityJSON
  decides the method from the LoD number alone and no CityJSON document states
  how its geometry was obtained, so every such height carries
  "LoD >= 2 treated as a surveyed/cadastral 3D model: the document does not
  state how its geometry was obtained". OSM never emits `surveyed`/
  `authoritative`.
- **The legacy `HeightQuality` has one tier per `HeightMethod`** (`surveyed`,
  `explicit`, `derived`, `levels`, `inferred`, `default`) so it cannot disagree
  with `quality.height.level` about the same value. Before this, a
  geometry-derived height rendered as "Explicit height". The buildings layer's
  colour `match` and the legend are both DERIVED from `HEIGHT_QUALITY_COLORS`
  rather than hand-listed, so a tier can never be silently omitted from one and
  not the other.
- **A DEM's own caveats reach the numerical result.** The strings are authored
  once in `@opensun/terrain`'s `buildDemQuality`; `prepareScene` forwards them as
  `data-limitation`s, and derives one from `TerrainRef.model` alone when a scene
  declares a DSM with no quality block. A shadow/exposure answer computed from a
  DSM or an unclassified mosaic therefore says so; a DTM is silent.
- Dedup is biased against false merges. Never merge: two candidates from the
  SAME provider; a building part against a non-part. Geometry merge needs
  IoU >= 0.6 AND centroid distance <= 25 m. A shared party wall scores IoU 0.
- Provider trust order (`cityjson`, `overture`, `osm`) only breaks EXACT ties.
- Conflicts are recorded, never averaged. Footprint disagreement below IoU 0.9,
  height disagreement beyond max(2 m, 15%). The selected value's quality gains
  the `provider-conflict` issue.
- Determinism: candidates sorted by id first, union-find merges toward the lower
  index, groups emitted in ascending root order, every tie has an explicit rule.
  `CandidateGroup.matchedBy` is derived from the members, not accumulated during
  the merges (a union-find root changes as a set grows, so an accumulated flag
  reported whichever merge happened last).
- `TERRARIUM_SOURCE.model` and `MAPBOX_TERRAIN_RGB_SOURCE.model` are `"unknown"`,
  not `"DTM"`: the mosaic mixes lidar bare earth (3DEP, Kartverket) with SRTM
  C-band radar, which reflects off canopy and rooftops.
- `MAPBOX_TERRAIN_RGB_SOURCE` is a descriptor only: no token is shipped and no
  request is ever made to it. **No DSM source is shipped** — no free global DSM
  endpoint was found, and inventing a URL would be worse than admitting the gap.
  The DSM code path is real and tested (a local fixture + `?scene=quality`).
- CityJSON accepts ONLY geographic WGS84 CRS. Any projected CRS is rejected as
  `unsupported-capability` rather than reprojected.
- Overture/CityJSON take ALREADY-FETCHED data in `loadScene`
  (`overtureBuildings`, `cityJsonDocument`).
- Vegetation Phase 2 fields go THROUGH `parseVegetationObstacle`; the boundary
  validator stays the only place provider data is checked.
- DEM source selection is list order, first success. No scoring, no racing.
- `rejectedByProvider` counts building providers by construction (the loader
  knows which provider it called). It is NOT derived from `Failure.source`, which
  holds a feature id.

## Critique round (2026-10-21)

First critique: FAIL, 11 ranked defects. All fixed:

| # | Defect | Fix | Pinned by |
| --- | --- | --- | --- |
| 1 | `authoritative-lod` claimed from LoD alone, silently | assumption string + `DATA_MODEL.md` | provider-cityjson parse.test |
| 2 | DEM caveat never reached the numerical result | `prepareScene` forwards terrain quality assumptions | visibility.test + scene-load.test (analyzePoint) |
| 3 | rejection counts derived from a feature-id prefix | per-provider attribution at the call site | scene-load.test |
| 4 | derived height rendered as "Explicit height" | legacy `derived` tier, driven through every Record | tsc exhaustiveness + e2e legend |
| 5 | doc said the geometry parsers were internal | doc updated for `parsePolygonRings` | — (doc) |
| 6 | `Failure` snippet missing two fields | doc updated | — (doc) |
| 7 | roof limitation recorded but not surfaced | inspector line + fixture ridge + e2e | e2e quality-inspector-roof + screenshot |
| 8 | `roof:height` interpretation implied | assumption in OSM + Overture, tests updated | overture parse.test |
| 9 | `isRoofShape` doc contradicted its list | comment fixed; OSM adds `unknown-roof` | — |
| 10 | `waitForPaint` resolved on timeout, timer leaked | returns boolean, clears timer, harness asserts painted | e2e (all 25) |
| 11 | stale comments / state | dq05 comment fixed, this file rewritten | — |

Deviation: AGENTS.md specifies Opus as the critic. No Opus (or Sonnet) model is
available in this environment — only `opencode/deepseek-v4.1-flash-free`,
`beam-free`, `big-pickle` — so the critic and the investigator ran as general
subagents. The model-policy split in AGENTS.md is therefore not literally
enforceable here; the process (independent read-only review with file:line
evidence, PASS|FAIL) was kept.

Second round (re-verification of the fixes): FAIL on one half-fix, now closed:

| # | Defect | Fix |
| --- | --- | --- |
| R1 | the buildings-layer colour `match` omitted the new `derived` tier, so a geometry-derived height painted fallback red while the legend called it purple | the match expression is now BUILT from `HEIGHT_QUALITY_COLORS` (same trick as `ROOF_SHAPE_NAMES`), so a tier cannot be omitted; the fixture gained a CityJSON LoD1 building and the new e2e `quality-legend-tiers` pins the legend count + inspector; screenshot inspected (purple, not red) |
| R2 | `docs/DATA_MODEL.md`'s Phase 1 `heightQuality` table still listed 5 tiers | `derived` row added |
| R3 | the validator's new `derived` acceptance was unpinned | added to `validate.test.ts`'s `it.each` |
| R4 | OSM `roof:shape=unknown`, the `isRoofShape` unknown case and the OSM `roof:height` assumption were unpinned | two new tests in `provider-osm/parse.test.ts` |
| R5 | `waitForPaint` false is pinned only by the e2e harness assertion | accepted: it is a browser-timing behaviour, so e2e is the right level. Timeout raised 2 s -> 5 s so a benign slow-tile run cannot fail a scenario |

## Simplification sweep (before the critique)

Removed: three drifting roof-shape whitelists (now one exhaustive map in
data-model); ~60 duplicated lines of ring validation in `provider-overture`
(now delegates to data-model's exported `parsePolygonRings`); `TEST_DSM_SOURCE`
(dead; `docs/LICENSING.md` had claimed tests fetched it — corrected);
`DemSource.nativeResolutionMetres` (0 reads); `BuildingCandidate.partOf`
(write-only); a duplicate `DEFAULT_CROWN_RADIUS_M`; the `validateTop` alias;
`locatePointInRing` from the geometry index; `ConflateOptions.minMergeIoU`/
`maxMergeCentroidMetres` (no caller); a dead `indexById` map; five exports used
only inside their own module; and formatting churn a builder introduced in
`packages/analysis/{tsconfig,package}.json`. Two change-detector tests replaced
with independent literals.

Deliberately kept, with reasons: `LoadedScene.terrainQuality` and
`ElevationGridLoad.quality` duplicate `terrainRef.quality` by REFERENCE (same
immutable object, so no drift is possible; removing them would churn ~20 sites
for no behavioural gain); the test fixture builders duplicated between
`packages/analysis` and `validation/` (deduping needs a test-only module
exported from a package and imported by the non-typechecked `validation/` tree);
the dq fixtures' overlap with package-level tests (layered pins at different
seams — verification outranks deleting cheap tests); `DataQualityIssue`'s
`stale-source` (specified verbatim in AGENTS.md); `crownDiameterMetres`/
`leafType` (documented world-model contract, extracted from real tags);
`DemSource.verticalDatum`/`version` (the only channel a real DEM source can
record a datum through, and the UI shows them).

## Performance (re-measured 2026-10-21)

Conflation, 2 providers of duplicate footprints on a grid (metres -> lon/lat via
`enuToLonLat`, so the input is valid; a probe deleted afterwards):

| candidates | buildings out | merges | ms |
| --- | --- | --- | --- |
| 200 | 100 | 100 | 50.6 |
| 500 | 250 | 250 | 107.9 |
| 1000 | 500 | 500 | 218.5 |
| 2000 | 1000 | 1000 | 459.0 |

Same shape as the 2026-09-13 figures (61.1 / 125.5 / 253.2 / 541.7), slightly
faster after the sweep removed a dead index build. Still O(n^2) pair testing with
a bounding-box reject; well inside the seconds an Overpass round trip already
costs, so no spatial index is warranted. Conflation runs once per scene load, not
per query, so the Phase 1 query numbers (point query 0.097 ms, daily exposure
43.351 ms) are unaffected.

## Harness fix behind the screenshot evidence

`e2e/harness.ts` screenshots only AFTER `window.__opensun.waitForPaint()`
resolves true. A MapLibre style change reaches the canvas several render frames
after the React update that caused it (measured: the quality overlay appears on
the 4th `render` event), so the previous run's overlay artifact showed the
overlay OFF while the test asserted it ON. The harness now fails loudly if the
map never paints, instead of silently producing a stale artifact.

## Blockers / known risk

Nothing in this list is an unaddressed defect. Each entry is either fixed, or a
deferred feature whose absence FAILS LOUDLY (never a silently wrong answer), or a
limitation of the data model that no code here can remove. The reason is stated
for each.

Closed this round:

- **No CI / unenforced pins / `validation/` untypechecked — FIXED.** CI (which
  did exist) now runs `typecheck`, `test`, `build` AND the whole headless e2e
  suite, uploading `artifacts/`. Every command in that workflow is verified
  locally at the versions CI will use; the workflow FILE itself cannot be
  exercised here (no GitHub runner), so its YAML is validated by parse only.
  `validation/tsconfig.json` added and
  `tsc -p validation` wired into `npm run typecheck`; it immediately found two
  real type errors (one in `dq09`, and it proved no package needs DOM). The pvlib
  pin is now enforced by `validation/pvlib/pins.test.ts` plus, for the table
  VALUES, by the 629-case numeric comparison — see
  `docs/SCIENTIFIC_VALIDATION.md` for exactly what is and is not enforced.
- **A package used DOM globals — FIXED.** `decodeImageBitmap`
  (`createImageBitmap`, `OffscreenCanvas`, `Blob`) lived in `@opensun/terrain`,
  which made the package browser-only and contradicted `ARCHITECTURE.md`'s
  "no package may import DOM". It now lives in `apps/web/src/image-decode.ts`,
  its only consumer. `validation/tsconfig.json` deliberately has no DOM lib, so
  this cannot regress unnoticed.
- **`rejectedByProvider` covered buildings only — FIXED.** DEM records are
  attributed to the source that answered (or the first configured one).
- **CityJSON guessed ground surface — FIXED (surfaced).** When no
  `GroundSurface` semantics exist, the footprint quality now states that the
  lowest-z / largest-area rule was used and that a split-level base may be
  mis-picked. The level was already `derived`.
- **CityJSON envelope + parts both becoming obstacles — FIXED (surfaced).**
  Both are still emitted: dropping the parts flattens a stepped building, and
  dropping the envelope can lose a building whose parts cover only part of it.
  Each record now says which it is in `footprintQuality.assumptions`, and the
  policy is documented in `docs/DATA_MODEL.md`.
- **No `BuildingCandidate` validator — FIXED (pinned).**
  `validation/data-quality/candidate-invariants.test.ts` runs all three real
  parsers and asserts the contract: namespaced unique ids, closed rings, finite
  base heights, `height.value > 0`,
  `level === HEIGHT_METHOD_LEVEL[method]`, and that no provider ever emits
  `fallback-constant`.

Deferred features and inherent limitations:

- **Live endpoints are never observed.** No route to Overpass / AWS / Overture
  in this environment, and a suite that depends on public endpoints is neither
  deterministic nor polite. `docs/DEVELOPMENT.md` now documents precisely what is
  not observed and gives the hand-run `curl` commands to observe it.
- **CityJSON in a projected CRS is rejected, not reprojected.** Needs a
  reprojection library. The registry IS reachable here, so the blocker is not
  availability but VERIFICATION: a wrong transform silently misplaces geometry —
  the most expensive failure class — and there is no independent reference
  available offline (published control points) to validate a UTM/ETRS89
  transform against. Until one exists, `unsupported-capability` naming the CRS is
  the safe behaviour. This is the largest remaining capability gap.
- **Roofs are flat prisms.** The CPU engine extrudes prisms, so a pitched roof's
  ridge does not cast its true shadow. Fixing it needs a roof-surface geometry
  model (a real feature, not a patch); the ridge is recorded, and the inspector
  states that shadows use the eaves.
- **OSM `roof:height` / Overture `roof_height` datum is unstated** by both
  schemas. The interpretation is carried as an assumption string; only a real
  dataset can settle it.
- **`authoritative-lod` rests on the LoD number alone.** No CityJSON document
  states how its geometry was obtained, so the claim is an assumption string
  rather than a verified fact. Same for the OSM/Overture tag vocabularies that
  decide a height method.
- **CityJSON geometry scope:** `CompositeSolid` / `MultiSolid` /
  `GeometryInstance` are named in a failure and skipped, never guessed at.

## Resume

- `packages/data-model`: `quality.ts` (`ROOF_SHAPE_NAMES`/`isRoofShape`),
  `candidate.ts` are the Phase 2 contract.
- `packages/provider-overture`: `parseOvertureBuildings`; geometry delegates ring
  rules to data-model's `parsePolygonRings`.
- `packages/provider-cityjson`: `parseCityJson`. Applies `transform` scale/
  translate; heights are the EXTENT `maxZ - minZ`; the LoD >= 2 survey claim is
  an assumption string.
- `packages/provider-osm`: `parseOverpassCandidates` (new) and
  `parseOverpassJson` (unchanged Phase 1 signature) share ONE height resolver,
  `resolveBuildingHeight` in `height.ts`.
- `packages/terrain`: `demResolutionMetres`, `loadElevationGridWithFallback`;
  `DemSource` carries `id`/`model`/`datasetId`/`quality`; the DEM quality
  assumptions are the single source of the double-count caveat.
- `packages/shadow-cpu`: `prepareScene` forwards those caveats into every
  result's `limitations`.
- `packages/analysis`: `conflateBuildings`, `NO_CONFLATION`, `loadScene`
  (returns `terrainRef`, `terrainQuality`, `metrics`, `conflictCount`,
  `rejectedByProvider`).
- `apps/web`: the quality inspector + overlay/legend drive the NEW model where
  present and the legacy tier otherwise.
- `validation/data-quality/dq01..dq12` — each fixture asserts input, selected
  result, provenance, quality and limitations/conflicts.
- Deferred, recorded not built: WebGPU compute, surface/facade analysis, annual
  irradiance, PV, thermal comfort, large-scale precomputation, accounts/backend,
  generic plugin framework, full BIM/IFC, CityJSON projected-CRS reprojection.
