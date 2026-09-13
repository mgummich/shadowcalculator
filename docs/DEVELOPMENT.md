# Development

## Commands

| What | Command |
| --- | --- |
| Install | `npm install` (once: `npx playwright install chromium`) |
| Dev server | `npm run dev` → http://127.0.0.1:5173 |
| Typecheck | `npm run typecheck` (app only: `npx tsc -b apps/web`, harness: `npx tsc -p e2e`) |
| Unit tests | `npm test` (vitest, packages only) |
| E2E / verification | `npx playwright test` |

`@playwright/test` is a devDependency of `apps/web`; npm workspaces hoists it, so
`npx playwright test` works from the repo root where `playwright.config.ts` lives.

The Playwright `webServer` builds the app and serves the production bundle on
`http://127.0.0.1:4173`. Nothing to start by hand.

## URL parameter contract

The app reads its whole initial state from the query string, so any run is
reproducible. All params are optional; unknown params are ignored.

| Param | Type | Default | Meaning |
| --- | --- | --- | --- |
| `t` | ISO-8601 instant, e.g. `2026-06-21T10:00:00Z` | current wall clock | Frozen UTC instant the app renders for. Supply it for any reproducible run. |
| `lat` | degrees, WGS84 | `48.1372` | Initial map centre latitude. |
| `lon` | degrees, WGS84 | `11.5756` | Initial map centre longitude. |
| `zoom` | number | `4` | Initial map zoom. |
| `scene` | string | none | Reserved: named reference scene id. Parsed, not yet used — no scenes exist. |

Unparseable values fall back to the default rather than throwing.

The time control is a native `<input type="datetime-local">` whose value is read
and written as **UTC wall clock**, not machine-local time. This keeps the screenshot
and the state identical regardless of the host timezone.

## Verification harness

`e2e/scenarios.spec.ts` defines scenarios; `e2e/harness.ts` runs them. Each writes:

```
artifacts/<scenario>/screenshot.png
artifacts/<scenario>/diagnostics.json
```

`artifacts/` is gitignored. Playwright's own trace/attachment output goes to
`artifacts/.playwright/`.

A run **fails** on any console error, uncaught page error, `window.onerror`
event, or unhandled rejection — in any scenario.

### diagnostics.json

Read from the single global `window.__opensun.collect(fpsDurationMs)`.

Measured for real today:

- `fps` — `{ frames, fps, frameTimeMsMean, frameTimeMsP95 }` from a
  `requestAnimationFrame` sampling window (1000 ms by default). No frames painted
  means `fps: 0`; the number is never synthesised.
- `map.loaded`, `map.styleUrl`, `map.attribution` (text actually in the DOM).
- `errors`, `unhandledRejections`, plus harness-side `consoleErrors` / `pageErrors`.
- `state` — the frozen timestamp, centre and zoom actually in use.

Reported as `null` with a reason in `reasons` until the owning package lands:
`obstacleCount`, `terrainStatus`, `providerFailures`, `backend`, `sun`,
`queryTimingsMs`. **Never replace a `null` with a placeholder number.**

### Science seam

`computeSunPosition()` in `apps/web/src/app.tsx` is the single seam where
`@opensun/solar` plugs in. It returns `null` today and the UI shows
"not computed yet". The app implements no physics.

## Basemap

MapLibre demo tiles (`https://demotiles.maplibre.org/style.json`) — vector, no API
key, no sign-up. Underlying data is Natural Earth (public domain). The style's own
attribution string is blank, so the app supplies the credit explicitly via
`customAttribution`. E2E therefore needs network access to that host.
