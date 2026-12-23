# OpenSun Architecture

## One sentence
Providers fetch external data, normalise it into one world model, the CPU engine
answers solar questions about that model, and the renderer draws what the engine
already decided.

## Layers

```
provider-osm            Overpass transport + parse + validate
provider-overture       Overture buildings parse + validate
provider-cityjson       CityJSON / LoD2 parse + validate
terrain/source.ts       DEM tile transport + decode, multi-source with fallback
        |
        v  normalised BuildingCandidate (packages/data-model)
analysis/conflate.ts    identity/dedup + field-level selection + conflicts
        |
        v  normalised world model (packages/data-model)
geometry / terrain      pure spatial primitives, ENU frames, DEM sampling
        |
        v
shadow-cpu              authoritative engine: visibility, shadows, exposure
        |
        v
analysis                loadScene / analyzePoint seam, provenance rollup
        |
        v
apps/web                MapLibre rendering, interaction, provenance UX
```

A provider's own schema never leaves its package. Every provider converges on
`BuildingCandidate`, conflation turns many candidates into one `BuildingObstacle`
per real building, and analysis and rendering only ever see world-model types.
The selection and deduplication policy is documented in `docs/DATA_MODEL.md` and
pinned by `validation/data-quality`.

Dependencies point downward only. No package may import React, DOM, or MapLibre —
only `apps/web` may. This is the single most important invariant in the repo.

It is enforced structurally, not by review: `validation/tsconfig.json` compiles
every package with `lib: ["ES2022"]` and no DOM lib, and it is part of
`npm run typecheck`, so a package that reaches for a browser global
(`createImageBitmap`, `OffscreenCanvas`, `document`, …) fails the build. That is
how `decodeImageBitmap` was found living in `@opensun/terrain` and moved to
`apps/web/src/image-decode.ts`.

There is no `map-maplibre` package and no `shadow-gpu`. Neither earned its keep at
Milestone 1: MapLibre code lives in `apps/web`, and there is no GPU path at all, so
`backend` is always `"cpu"`. A package appears when it has content.

## Boundaries and why they exist

| Package | Boundary it defends |
| --- | --- |
| `data-model` | One authoritative representation; all providers converge here |
| `solar` | Sun position is a closed scientific problem with external ground truth |
| `geometry` | Coordinate frames and intersection math, independent of what is being shadowed |
| `terrain` | DEM math must affect analysis even when terrain is not rendered |
| `provider-osm` | Transport (network, retries) is separated from parsing (pure, testable) |
| `shadow-cpu` | Reference implementation; defines correct answers |
| `provider-overture` | Overture's GERS ids, `sources[]` cross-references and schema stop here |
| `provider-cityjson` | CityJSON's quantised vertex grid, LoD levels and semantic surfaces stop here |
| `analysis` | Composes the providers and the engine; the only place orchestration, conflation, provenance rollup and the solar-day window live, so React does none of it |

## Coordinate frames
- Geographic boundary: WGS84 lon/lat degrees + ellipsoidal/orthometric height (metres).
- Internal geometry: local ENU metric frame anchored at a scene origin, metres.
- Angles: radians internally. Degrees only in UI strings and external APIs.
- Time: UTC epoch milliseconds internally. Local time only at the UI edge.

## Determinism
Given the same world model, timestamp and sampling interval, every query returns
bit-identical results. No wall-clock reads, no `Math.random`, no iteration over
unordered maps in result-affecting code. Floating point is fixed by fixing the
operation order, not by rounding at the end.

## Failure model
Discriminated results, not exceptions, for expected failure classes:
`malformed-input`, `provider-unavailable`, `unsupported-capability`,
`data-limitation`. Programming errors throw. Nothing is silently swallowed, and
missing geometry is reported as missing, never synthesised.

## What is deliberately absent
No state-management library, no dependency injection container, no plugin system,
no worker pool, no caching layer. Each may be added later when profiling or a
concrete duplication problem justifies it, per `AGENTS.md`.
