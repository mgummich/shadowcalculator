# OpenSun Architecture

## One sentence
Providers fetch external data, normalise it into one world model, the CPU engine
answers solar questions about that model, and the renderer draws what the engine
already decided.

## Layers

```
provider-osm / provider-dem        external fetch + parse + validate
        |
        v  normalised world model (packages/data-model)
terrain / vegetation / geometry    pure spatial primitives
        |
        v
shadow-cpu (authoritative) ---- parity ----> shadow-gpu (optional)
        |
        v
analysis                           temporal queries, exposure
        |
        v
map-maplibre -> apps/web           rendering, interaction, provenance UX
```

Dependencies point downward only. Nothing below `map-maplibre` may import React,
DOM, or MapLibre. This is the single most important invariant in the repo.

## Boundaries and why they exist

| Package | Boundary it defends |
| --- | --- |
| `data-model` | One authoritative representation; all providers converge here |
| `solar` | Sun position is a closed scientific problem with external ground truth |
| `geometry` | Coordinate frames and intersection math, independent of what is being shadowed |
| `terrain` | DEM math must affect analysis even when terrain is not rendered |
| `provider-osm` | Transport (network, retries) is separated from parsing (pure, testable) |
| `shadow-cpu` | Reference implementation; defines correct answers |
| `analysis` | Time-domain aggregation, independent of the instantaneous engine's internals |
| `map-maplibre` | Keeps MapLibre-specific code out of both science and React |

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
