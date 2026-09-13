# OpenSun Data Model

`packages/data-model` is the authoritative normalised world model. Providers
converge here; everything downstream consumes these types and trusts them.

## Units and frames

| Quantity | Representation in this model |
| --- | --- |
| Length / height | metres |
| Angles | radians |
| Time | UTC epoch milliseconds |
| Geometry coordinates | **WGS84 lon/lat degrees** (GeoJSON), in `Position` and `SceneOrigin` |

The model stores geographic coordinates, not metres. The local ENU metric frame
is a downstream projection performed in `packages/geometry`, anchored at
`Scene.origin`; no ENU value is ever stored here. Degrees appear only in
coordinates — every other angle downstream is radians.

Heights are metres above ground, not above the ellipsoid: `baseHeight` is the
ground-relative bottom of the obstacle, `roofHeight` / `topHeight` its top.
Ground elevation itself comes from the DEM identified by `Scene.terrain`.

## Types

Geometry (hand-written minimal GeoJSON subset, no dependency):
`Position`, `Point`, `LineString`, `Polygon`, `MultiPolygon`, `Geometry`.
`Position` is `readonly number[]` holding `[lon, lat]` or `[lon, lat, altitude]`;
validators enforce the length, finiteness and lon/lat ranges, so the looser type
costs nothing at the boundary. Polygon rings are outer-first, closed, >= 4
positions and >= 3 distinct positions. `MultiPoint`, `MultiLineString` and
`GeometryCollection` are absent until a provider actually produces one.

- `BuildingObstacle` — `footprint` (Polygon | MultiPolygon), `baseHeight`,
  `roofHeight`, `heightQuality`, `source`.
- `VegetationObstacle` — `geometry`, `baseHeight`, `topHeight`,
  `transmission.direct` (0..1 fraction of the direct beam passing through the
  canopy), optional `phenology`, `source`.
- `Scene` — `origin` (lon/lat, the anchor a consumer projects ENU from),
  `buildings`, `vegetation`, optional `terrain: TerrainRef` (`provider`,
  `datasetId`, `resolutionMetres`). `TerrainRef` identifies the DEM only;
  samples live in `packages/terrain`.
- `Source` — `{ provider, sourceId }`. Travels with every obstacle to the UI.

`Scene`, `SceneOrigin` and `TerrainRef` have no validator by design: a scene is
assembled inside the application from obstacles that already passed the boundary
validators, so it never crosses a trust boundary. That stops being true the
moment an origin comes from user-supplied data — URL parameters, persisted
state, a saved project file. `apps/web` already reads lon/lat from
`URLSearchParams` with only a finiteness check; whichever module does that must
validate the range there, or `parseScene` must be added here and called on that
path.

## Phenology

`phenology` is `{ leafOnStart, leafOnEnd }`, day-of-year 1..366, interpreted as
the half-open window `[leafOnStart, leafOnEnd)`: the canopy is leaf-on from the
start day up to but excluding the end day, so `leafOnStart === leafOnEnd` is a
zero-length window, i.e. leaf-off all year. Both
fields must be given together — a half-open window has no defensible meaning —
or the whole object omitted, in which case the parsed obstacle carries no
`phenology` key at all (an empty `phenology: {}` on input is dropped, not
preserved). `leafOnEnd < leafOnStart` is legal and means the leaf-on window
wraps the turn of the year.

## Height quality

`heightQuality` is mandatory on every building, best to worst:

| Value | Meaning |
| --- | --- |
| `surveyed` | Measured or authoritative dataset (LiDAR, cadastre) |
| `explicit` | The source stated a height directly (e.g. OSM `height`) |
| `levels` | Storey count times an assumed storey height |
| `inferred` | Derived from unrelated attributes (type, area, neighbours) |
| `default` | Blanket fallback constant; says nothing about this object |

A value is never upgraded downstream. The validator applies **no** fallback: a
provider that guesses must say so by passing `inferred` or `default`, and input
without a valid `heightQuality` is rejected as `malformed-input`.

## Failure model

```ts
type Failure =
  | { kind: "malformed-input"; detail: string; source?: string }
  | { kind: "provider-unavailable"; detail: string; provider: string }
  | { kind: "unsupported-capability"; detail: string }
  | { kind: "data-limitation"; detail: string }
type Result<T> = { ok: true; value: T } | { ok: false; failure: Failure }
```

`ok(value)` and `err(failure)` are exported so every package constructs these the
same way. Expected failures are returned; programming errors throw. This module
only ever emits `malformed-input`; the other kinds belong to providers and
engines.

## Validation boundary

Validate at the boundary, once: raw external GeoJSON-ish input -> obstacle.

```ts
parseBuildingObstacle(input: unknown): Result<BuildingObstacle>
parseVegetationObstacle(input: unknown): Result<VegetationObstacle>
```

These two are the entire public surface; the geometry parsers are internal.

Rejected, with `detail` naming the offending field path: non-object input;
missing, blank or whitespace-only `id`, `source.provider` or `source.sourceId`
(accepted strings are stored trimmed); missing or non-finite heights; a top at or
below its base; missing or unknown `heightQuality`; unsupported geometry type
(including `Point` as a building footprint); empty polygon/multipolygon
coordinates; rings shorter than 4 positions, unclosed, or with fewer than 3
distinct positions (which would collapse to zero-length edges downstream);
positions that are not 2 or 3 finite numbers; longitude
outside ±180 or latitude outside ±90; `LineString` with fewer than 2 positions;
`transmission.direct` outside 0..1; non-integer or out-of-range day-of-year; a
half-specified leaf-on window.

Not checked, deliberately:

- Ring winding order, self-intersection and hole containment.
- Zero-area rings that are not caught by the distinct-position rule — a
  collinear ring such as `[[0,0],[1,1],[2,2],[0,0]]` has 3 distinct positions and
  is accepted. Area and collinearity are `packages/geometry`'s concern.
- Height magnitude: `roofHeight: 1e12` is accepted. Plausibility filtering needs
  provider-specific knowledge (typical storey heights, dataset quirks) and
  belongs in the provider, which can also record the outcome in `heightQuality`.

These are only worth moving here if a consumer proves it needs them at the
boundary.

Everything past these functions is normalised and trusted — engines and the
renderer must not re-check it.
