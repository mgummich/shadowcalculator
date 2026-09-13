# OpenSun State

Status: Wave 1 verified, Wave 2 in progress
Phase: build
Wave: 2 (provider-osm, terrain, shadow-cpu, MapLibre integration)
Next action: review W2-OSM and W2-TER when they land; then build shadow-cpu on
top of geometry + terrain; then wire the sun seam in apps/web.

## IDs
| ID | State | Owner | Files | Evidence |
| W1-DM | TODO | builder | packages/data-model | - |
| W1-SOL | TODO | builder | packages/solar, validation/pvlib | - |
| W1-GEO | TODO | builder | packages/geometry | - |
| W1-LIC | TODO | builder | docs/LICENSING.md, THIRD_PARTY_NOTICES.md | - |
| W1-VER | TODO | builder | apps/web shell + e2e harness | - |

## Baseline
Build: npm run build (vite) ok
Types: npm run typecheck clean; e2e via npm run typecheck:e2e
Lint: none configured (deliberate)
Tests: npm test — 127 passing at Wave 1 integration
E2E: npm run test:e2e — 2 scenarios (boot, datetime-change) pass

## Validation
Solar: VERIFIED vs pvlib 0.15.2, 629 cases 2000-2050. Max |d elevation| 5.04e-12 deg,
  max |d azimuth| 1.38e-11 deg. NREL A.5 anchor: zenith 3.7e-6 deg, azimuth 3.7e-5 deg.
  Tolerance 5e-4 deg, declared before measuring, never weakened.
Visibility: none (shadow-cpu not built)
Terrain: in progress
Exposure: none
GPU parity: n/a (no GPU path)

## Performance
FPS: 60.5 fps / 16.5 ms mean / 16.8 ms p95, headless Chromium, boot scenario
Point: unmeasured (no engine yet)
Exposure: unmeasured

## Blockers
- apps/web reads lat/lon from URLSearchParams with only a finiteness check; needs
  range validation at that trust boundary.
- maplibre-gl LICENSE.txt is not shipped with the web bundle; data attribution for
  OSM/DEM sources is not yet surfaced in the map UI.
- No CI. The pvlib pin and the spa-tables.ts byte-identity check are unenforced.

## Decisions
- npm workspaces + Vite + Vitest. No monorepo tool (nx/turbo) until measured need.
- No lint/prettier yet; tsc strict is the gate.
- Apache-2.0.
- SunLife upstream could not be located (no repo, no LICENSE). Treated as no-port.
- SPA coefficient tables are extracted from pvlib source (BSD-3-Clause), not
  independently transcribed. Notice retained in THIRD_PARTY_NOTICES.md.
- Empty packages are deleted, not reserved. A package appears when it has content.
- Phenology window is half-open [leafOnStart, leafOnEnd); analysis must honour this.
- Basemap: demotiles.maplibre.org (Natural Earth, public domain). E2E needs network.

## Resume
- Verified foundation: data-model, solar, geometry (pending review), licensing.
- packages/geometry exports lonLatToEnu/enuToLonLat, pointInPolygon, rayVsPrism,
  projectPrismShadow, pointInProjectedShadow; epsilons live only in epsilon.ts.
- packages/solar exports getSunPosition, apparentAltitude, deltaT.
- Milestone 1 remaining: provider-osm, terrain, shadow-cpu, analysis, map wiring,
  selection panel with provenance.
