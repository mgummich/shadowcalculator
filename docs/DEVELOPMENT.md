# Development

## Commands

| What | Command |
| --- | --- |
| Install | `npm install` (once: `npx playwright install chromium`) |
| Dev server | `npm run dev` → http://127.0.0.1:5173 |
| Typecheck | `npm run typecheck` (covers packages, `apps/web` and `e2e/`) |
| Unit tests | `npm test` |
| E2E / verification | `npm run test:e2e` |

`@playwright/test` is a devDependency of `apps/web`; npm workspaces hoists it, so
`npm run test:e2e` works from the repo root where `playwright.config.ts` lives.

The Playwright `webServer` builds the app and serves the production bundle on
`http://127.0.0.1:4173`. It does **not** reuse a server it did not start, so a
stale `vite preview` can never be tested by accident. Set
`OPENSUN_E2E_REUSE_SERVER=1` to opt into reuse while iterating locally.

## URL parameter contract

The app reads its whole initial state from the query string, so any run is
reproducible. All params are optional; unknown params are ignored.

| Param | Type | Range | Default | Meaning |
| --- | --- | --- | --- | --- |
| `t` | ISO-8601 instant, e.g. `2026-06-21T10:00:00Z` | parseable | current wall clock | Frozen UTC instant the app renders for. Supply it for any reproducible run. |
| `lat` | degrees, WGS84 | `[-90, 90]` | `48.1372` | Initial map centre latitude. |
| `lon` | degrees, WGS84 | `[-180, 180]` | `11.5756` | Initial map centre longitude. |
| `zoom` | number | `[0, 24]` | `4` | Initial map zoom. |
| `scene` | string | one of `solar`, `buildings`, `terrain`, `shadows`, `exposure` | none | Loads a bundled synthetic scene from `apps/web/src/verify-scenes.ts`. No network, no clock — the run is reproducible. An unknown id is a param error, not a crash. |

The query string is a trust boundary. An out-of-range or unparseable value is
**rejected, never clamped**: the app falls back to the default, lists the
rejection in a red block in the HUD, and reports it in `diagnostics.paramErrors`.
`?lat=999` does not become 90.

The time control is a native `<input type="datetime-local">` whose value is read
and written as **UTC wall clock**, not machine-local time.

## Verification harness

`e2e/scenarios.spec.ts` defines scenarios; `e2e/harness.ts` runs them. Each writes:

```
artifacts/<scenario>/screenshot.png
artifacts/<scenario>/diagnostics.json
```

`artifacts/` is gitignored. Playwright's own output goes to `artifacts/.playwright/`.

A run **fails** on any console error, uncaught page error, `window.onerror` event,
or unhandled rejection — in any scenario. `boot` additionally fails if nothing was
actually drawn (see `renderedFeatureCount`); `map.loaded` alone is not evidence of
pixels, since a style with every layer stripped still loads cleanly.

Screenshot determinism: Chromium is launched with `--lang=en-GB` and
`timezoneId: "UTC"`. `locale` alone does *not* pin how Chromium renders
`<input type="datetime-local">` — it follows the browser UI language, so the
`--lang` flag is what makes the artifact host-independent.

`frames` is the only non-byte-reproducible part of `diagnostics.json`; every other
field is stable across runs on the same machine.

### diagnostics.json

Read from the single global `window.__opensun.collect(frameSampleMs)`.

Measured for real today:

- `frames` — MapLibre `render` events counted over a real `easeTo` camera movement:
  `{ renders, renderFps, renderFrameTimeMsMean, renderFrameTimeMsP95 }`. The camera is
  restored afterwards. `rafCadenceFps` in the same object is the browser's vsync
  cadence over that window and is **not** app throughput — a blank page reports ~60
  there too; it is kept only as the ceiling the render rate is judged against.
  Frame times are intervals between two observed renders; there is no synthetic
  first gap from the call site to the first event.
- `map.renderedFeatureCount` — `queryRenderedFeatures().length`, i.e. what MapLibre
  actually has on screen. `0` means the map is blank.
- `map.loaded`, `map.styleUrl`, `map.attribution` (text actually in the DOM).
- `sun` — `{ azimuthRad, altitudeRad, azimuthDeg, altitudeDeg }` from `@opensun/solar`.
  Radians are authoritative; degrees are the UI/artifact edge.
- `state`, `paramErrors`, `errors`, `unhandledRejections`, plus harness-side
  `consoleErrors` / `pageErrors`.

Now wired and non-null once a scene is loaded: `obstacleCount`, `terrainStatus`,
`providerFailures`, `backend` (always `"cpu"` — there is no GPU path), `queryTimingsMs`,
`analysis` and `shadowGeoJson`. The last is the unprocessed GeoJSON handed to MapLibre,
exposed so the e2e shadow assertion reads the engine's own output rather than
tile-simplified `queryRenderedFeatures` or React internals.

The rule still holds: a field that is genuinely unavailable stays `null` WITH a reason
in `reasons`. **Never replace a `null` with a placeholder number.** `state` and
`map.styleUrl` are `null` before the app mounts — not `0,0` and not `""`, which are
real values.

### Science seam

`computeSunPosition()` in `apps/web/src/app.tsx` is the single call site into
`@opensun/solar` (NREL SPA, validated against pvlib). The app implements no physics
and converts to degrees only for display. The e2e reference angles are pinned at
0.05° against values cross-checked with an independent NOAA implementation; they
prove the wiring, not the algorithm — accuracy is `packages/solar`'s own suite.

## Basemap and licences

MapLibre demo tiles (`https://demotiles.maplibre.org/style.json`) — vector, no API
key, no sign-up. Underlying data is Natural Earth (public domain). The style's own
attribution string is blank, so `ATTRIBUTIONS` in `apps/web/src/app.tsx` lists the
sources explicitly. `buildAttribution()` returns credit DATA (label + href), rendered
as plain JSX — a source's own strings can never become markup. A source is credited
only when its `status` is `"loaded"`: a failed fetch contributed no data, so crediting
it would be misattribution. It is reported as a failure in the panel instead.

`maplibre-gl/LICENSE.txt` is copied from the installed package into the bundle at
`/licenses/maplibre-gl-LICENSE.txt` by a Vite plugin (and served in dev), and linked
from the attribution control. It is read from `node_modules` at build time so it can
never go stale; it carries appended attributions for mapbox-gl-js, glfx.js and
d3-color, so the bare BSD text is not a substitute.

E2E needs network access to `demotiles.maplibre.org`.
