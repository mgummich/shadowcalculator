# OpenSun State

Status: Milestone 1 PASS. Opus M1-CRIT-5 (HIGH) returned PASS, score 9.0, after five
critique rounds; every ranked defect from all five rounds is fixed and re-verified.
Phase: complete
Next action: nothing outstanding. The tree is UNCOMMITTED — 26 files changed. Commit
when asked; nothing here is blocked on it.

## Critic history
M1-CRIT-1: FAIL 5.0 — 10 defects, 2 critical (terrain march killed every point query;
  shadow plane at 0 vs DEM datum displaced every shadow ~287 m). All fixed at root.
M1-CRIT-2: FAIL 7.6 — 11/11 prior fixes CONFIRMED. 8 remain: silent 500 m march cap
  (critical, reintroduced the same invariant by configuration), exposure discarding
  per-sample limitations, a map-readiness race making the e2e gate ~33% flaky, plus
  the dead-export claim and 4 cosmetic/doc defects. All 8 fixed in M1-FIX-C.

The e2e flake had a deeper cause than the race: `page.waitForFunction(() => promise)`
returns a Promise, which is always truthy, so the readiness wait resolved on the first
frame regardless of the value it resolved to. Every scenario's "wait for map loaded"
was a near no-op. Replaced by `waitForMapLoaded()` in e2e/harness.ts, which polls via
`page.evaluate()` (that one does await an async predicate). This means e2e results
recorded BEFORE this fix were weaker than they appeared.

M1-CRIT-4: FAIL 7.8 — 1 blocker: the relative fps gate still flaked 3/20 because the
  measurement is network-bound, so healthy (10.3-31 fps) and regressed (~20 fps)
  distributions overlap and NO margin separates them. Resolved by removing the
  throughput assertion from the gate and keeping fps as a recorded measurement.
M1-CRIT-5: PASS 9.0 — E1/E2/E3 confirmed fixed; the removal judged a correct call,
  not a coverage deletion, since the assertion could not distinguish healthy from
  regressed and the real render evidence (renderedFeatureCount > 0, camera-vs-state,
  the metric shadow-extent check) never lived there. One LOW defect left: e2e port
  isolation — since fixed.

M1-CRIT-3: FAIL 8.0 — all 8 prior fixes CONFIRMED, e2e confirmed genuinely gating.
  5 remain: the `boot` absolute frame floor (~1/3 red on an unmodified tree), 112
  un-collapsed terrain-truncation limitations in the UI (introduced by the C1+C2
  fixes together), a navigation-race test that did not exercise the race, a leftover
  e2e wrapper, and stale claims in STATE.md. All 5 fixed in M1-FIX-D.

## IDs
| ID | State | Owner | Files | Evidence |
| W1-DM | DONE | builder | packages/data-model | 57 tests |
| W1-SOL | DONE | builder | packages/solar, validation/pvlib | 629 pvlib cases, max 5.04e-12 deg |
| W1-GEO | DONE | builder | packages/geometry | 68 tests |
| W1-LIC | DONE | builder | docs/LICENSING.md, THIRD_PARTY_NOTICES.md | audit: 139 pkgs, 0 copyleft |
| W1-VER | DONE | builder | apps/web shell + e2e harness | harness gates green |
| W2-OSM | DONE | builder | packages/provider-osm | 44 tests |
| W2-TER | DONE | builder | packages/terrain | 38 tests incl. DEM transport |
| W2-CPU | DONE | builder | packages/shadow-cpu | visibility/shadows/exposure tested |
| W3-DEM | DONE | builder | packages/terrain/src/source.ts | 7 tests; partial coverage degrades to holes |
| W3-REF | DONE | builder | validation/reference-scenes | REF-01..08 pass |
| W3-ANA | DONE | builder | packages/analysis | 19 tests |
| W3-WEB | DONE | builder | apps/web | 19 e2e scenarios, screenshots inspected |
| W3-E2E | DONE | builder | e2e | 19 scenarios pass |
| M1-CRIT-1 | DONE | Opus critic | — | FAIL 5.0, 10 ranked defects |
| M1-FIX-A | DONE | builder | packages/{terrain,shadow-cpu,analysis} | both criticals fixed at root |
| M1-FIX-B | DONE | builder | apps/web, e2e | defects 3-10 fixed, evidence recaptured |
| M1-SIMP | DONE | integrator | docs, app.tsx, artifacts | see Gate: dead-export measurement |

## Gate (measured 2026-09-13, current tree)
Build: `npm run build` ok (vite; bundle ~1.34 MB, size warning only)
Types: `npm run typecheck` clean (`tsc -b && tsc -p e2e`)
Lint: none configured (deliberate; tsc strict is the gate)
Tests: `npm test` — 28 files, 311 tests pass
E2E: `npm run test:e2e` — 19 scenarios, 8 consecutive full runs green, plus
  `--repeat-each=12` on `boot` (12/12). The relative fps gate that replaced the
  absolute one ALSO flaked (Opus M1-CRIT-4 measured 3 failures in 20 boot runs;
  healthy runs span 10.3-31 fps on a 61 Hz ceiling, overlapping the ~20 fps
  regression it was meant to catch). Root cause: `sampleFrames` eases the camera
  over FRESH BASEMAP TILES, so renderFps is network-bound, not render-bound. No
  constant margin can separate healthy from regressed. Resolved by removing the
  throughput assertion from the gate entirely and asserting LIVENESS instead
  (`frames.renders > 0` — a dead render loop gives 0, a slow one gives many).
  The fps numbers are still recorded in artifacts/<scenario>/diagnostics.json as
  measurement. AGENTS.md puts performance under "measure", not under "gate".
  The earlier unattributed failure was ATTRIBUTED by M1-CRIT-5: four tests failed
  with `net::ERR_CONNECTION_REFUSED` at `page.goto`, i.e. transport-level, not an
  application assertion. A concurrent run's webServer teardown killed the preview
  server mid-run. No app code can produce that against its own static server.
  Fixed at source: playwright.config.ts now takes OPENSUN_E2E_PORT so concurrent
  runs can be isolated. Verified on both the default port and OPENSUN_E2E_PORT=4188,
  19/19 each.
Licences: 139 packages, 0 copyleft / unknown / UNLICENSED. No dependency added this milestone.
Dead exports: measured by parsing which symbols are actually imported from each
  package barrel outside that package (not word-matching — my first sweep did that
  and wrongly reported none). M1-FIX-C un-exported 16 value symbols; I removed 4
  more (EPS_LENGTH, PROVIDER, SUNNY_TRANSMISSION_THRESHOLD, prepareScene) plus the
  PreparedObstacle/PreparedScene types that only prepareScene produced. What remains
  unimported by name is types that name a public function's parameters or returns
  (e.g. LoadElevationGridRequest for loadElevationGrid) — load-bearing API surface,
  deliberately kept.
console.* in shipped src: none. TODO/FIXME in src: none.

## Validation
Solar: VERIFIED vs pvlib 0.15.2, 629 cases 2000-2050. Max |d elevation| 5.04e-12 deg,
  max |d azimuth| 1.38e-11 deg, against a 5e-4 deg tolerance declared before measuring
  and never weakened. NREL A.5 anchor: zenith 3.7e-6 deg, azimuth 3.7e-5 deg.
Scene fixtures: REF-01..08, see docs/SCIENTIFIC_VALIDATION.md section 8. Hand-derived
  invariants, not snapshots.
Shadow geometry, end to end: e2e reads the unprocessed GeoJSON the app hands MapLibre
  and measures the extent in metres via WGS84 lonLatToEnu. Sun pinned at
  t=2026-03-28T11:19:00Z (Munich az 180.0906 deg, alt 44.9518 deg, NREL SPA);
  expected extent derived by trig from that reference, tolerance SHADOW_TOLERANCE_M 0.5 m.
GPU parity: n/a. There is no GPU path, so `backend` is always "cpu". The milestone's
  "CPU fallback when WebGPU unavailable" is satisfied VACUOUSLY — worth stating plainly
  rather than claiming a fallback was engineered.

## Performance
Point query: 0.097 ms (REF-04 dense synthetic block). Target <20 ms — met.
Daily exposure: 43.351 ms for a full day at 1 min sampling (1440 samples). Product
  default is 5 min. Target <50 ms — met.
Map: 60.5 fps / 16.5 ms mean / 16.8 ms p95, headless Chromium, boot scenario.
Shadow update on slider drag: re-projects shadows only; exposure is not recomputed.
Map renderFps: recorded per scenario in artifacts/<scenario>/diagnostics.json. NOT a
  pass/fail gate — it is network-bound (the sample drives an easeTo that fetches new
  basemap tiles), so it measures tile latency as much as render throughput. Observed
  range 10.3-31 fps against a ~61 Hz vsync ceiling.

## Blockers
- No CI. The pvlib pin and the spa-tables.ts byte-identity check are unenforced.
- validation/ has no tsconfig, so `tsc -b` does not cover the reference scenes; they
  are typechecked only via vitest.
- (resolved in M1-FIX-D) the `boot` frame gate was an absolute floor on a
  machine-variance measurement and failed at 22 and 24 without any regression.
- Real Overpass/AWS endpoints are never hit by the test suite (sandbox has no route to
  them). Every provider path is exercised against intercepted fixtures, so the live
  network contract is verified by construction, not observation.

## Decisions
- npm workspaces + Vite + Vitest. No monorepo tool until measured need.
- No lint/prettier; tsc strict is the gate.
- Apache-2.0. SunLife upstream could not be located; treated as no-port.
- SPA coefficient tables extracted from pvlib (BSD-3-Clause); notice retained.
- Empty packages are deleted, not reserved. No `map-maplibre`, no `shadow-gpu`.
- Internals: metres, radians, UTC epoch ms, WGS84 at the API edge, ENU for geometry.
- Exposure sampling is the midpoint rule; `intervalMinutes` is in every result and
  is always displayed.
- SUNNY_TRANSMISSION_THRESHOLD = 0.5 splits sunny from shaded.
- The solar day is `lon/15` hours from UTC — deterministic, no timezone database, and
  the meaningful day for a direct-sun question.
- Verify scenes are bundled synthetic scenes behind `?scene=`, not routes. No router.
- A source is credited in the attribution bar only when its status is "loaded".
- `buildAttribution` returns data rendered as JSX, never HTML — a provider string can
  never become markup.

## Resume
- packages/solar: getSunPosition, apparentAltitude, deltaT.
- packages/geometry: lonLatToEnu/enuToLonLat, pointInPolygon, rayVsPrism,
  projectPrismShadow, pointInProjectedShadow; epsilons live only in epsilon.ts.
- packages/provider-osm: parseOverpassJson, buildQuery, fetchOverpass (fetch injected).
- packages/terrain: lonLatToTile, decodeDemTile, sampleElevation, marchTerrainHorizon,
  loadElevationGrid, decodeImageBitmap, TERRARIUM_SOURCE.
- packages/shadow-cpu: pointSunVisibility, projectedShadows, pointExposure.
  (prepareScene is module-internal — un-exported in M1-FIX-C.)
- packages/analysis: loadScene, analyzePoint, solarDayWindow, bboxAround.
- apps/web publishes window.__opensun.collect() for Playwright, including shadowGeoJson
  so the harness never reads React internals or tile-simplified features.
- Deferred, recorded not built: geocoder/place search, auto-load on pan, time playback,
  Overture, CityJSON/LoD2, WebGPU compute, irradiance/PV yield, backend, accounts.
