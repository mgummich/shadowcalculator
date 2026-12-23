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
| `derived` | Computed from the source's own geometry (e.g. CityJSON LoD < 2 extent) |
| `levels` | Storey count times an assumed storey height |
| `inferred` | Derived from unrelated attributes (type, area, neighbours) |
| `default` | Blanket fallback constant; says nothing about this object |

There is one tier per `HeightMethod` the provider pipeline can emit (see the
Phase 2 section), so this field and `quality.height.level` cannot disagree about
the same value.

A value is never upgraded downstream. The validator applies **no** fallback: a
provider that guesses must say so by passing `inferred` or `default`, and input
without a valid `heightQuality` is rejected as `malformed-input`.

## Failure model

```ts
type Failure =
  | { kind: "malformed-input"; detail: string; source?: string }
  | { kind: "provider-unavailable"; detail: string; provider: string }
  | { kind: "unsupported-capability"; detail: string }
  | { kind: "data-limitation"; detail: string; marchedMetres?: number; maxDistanceMetres?: number }
type Result<T> = { ok: true; value: T } | { ok: false; failure: Failure }
```

`marchedMetres`/`maxDistanceMetres` are set only on a terrain-march truncation
(`TerrainHorizon.truncation`), as numbers, so a caller collapsing many
per-azimuth truncations into one summary line never has to parse `detail`.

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

These two are the entire public surface of the *world-model* validators.
`parsePolygonRings` is also exported: it is the single implementation of the ring
rules (closed, >= 3 distinct positions, 2-3 finite in-range numbers), and a
provider parsing a GeoJSON-shaped geometry must apply those rules rather than a
second copy of them — `provider-overture` does exactly that. Everything else in
`validate.ts` is internal.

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

---

# Phase 2 — Data quality, provenance and the provider pipeline

## The pipeline

```
raw provider data
  -> validate            (at the provider boundary, once)
  -> normalized candidate (BuildingCandidate — metres, WGS84, validated geometry)
  -> identity / dedup     (conflateBuildings)
  -> field-level selection
  -> final OpenSun feature (BuildingObstacle)
```

Provider-specific schemas stop at the provider package. Nothing downstream of a
`BuildingCandidate` knows what Overpass, Overture or CityJSON look like, and
analysis and rendering only ever see normalized world-model types.

## Quality dimensions are separate

`packages/data-model/src/quality.ts` defines `DataQualityLevel`,
`DataQualityIssue`, `DataSourceRef` and `DataQualityResult` exactly as
`AGENTS.md` specifies. A building carries `BuildingQuality { footprint, height,
roof? }` and vegetation carries `VegetationQuality { geometry, height,
transmission }`.

There is deliberately **no single global confidence score**. An authoritative
footprint with a guessed height is a completely different thing from a guessed
footprint with a measured height, and one number cannot say which you have.

`issues.length > 0` is never a failure. `assumptions` holds human-readable
statements of what was assumed ("3 m per storey"), never a restatement of the
level.

## Height: method and quality

`HeightMethod` records *how* a height was obtained; `DataQualityResult.level`
records *how much to trust it*. They are separate because two providers can
reach the same level by different routes and the UI must be able to say which.

| Method | Rank | Level it may claim | Emitted by |
| --- | --- | --- | --- |
| `authoritative-lod` | 5 | `authoritative` | CityJSON, LoD >= 2 geometry only (assumed surveyed — see below) |
| `explicit-tag` | 4 | `explicit` | OSM `height`, Overture `height`, CityJSON `measuredHeight` |
| `geometry-derived` | 3 | `derived` | CityJSON LoD < 2 geometry extent |
| `levels` | 2 | `derived` | `building:levels` / `num_floors` / `storeysAboveGround` x floor height |
| `type-inference` | 1 | `inferred` | OSM building-type table |
| `fallback-constant` | 0 | `default` | selection, when nothing else exists |

`HEIGHT_METHOD_LEVEL` is the authority: a provider may not hand-pick a level
that its method does not justify. A value is never upgraded downstream.

Making an `authoritative` claim is an **assumption**, and the value carries it:
CityJSON decides the method from the LoD number alone, and no CityJSON document
states how its geometry was obtained. Every `authoritative-lod` height therefore
records the assumption string "LoD >= 2 treated as a surveyed/cadastral 3D model:
the document does not state how its geometry was obtained". A document that is
authentically surveyed and one that was extruded from footprints look identical
from the inside; the assumption is what keeps that visible instead of implied.

**A provider never applies the fallback constant.** When a provider knows
nothing about a height it emits the candidate with `height` absent, and
selection applies the single blanket default. Otherwise a provider's own guess
would compete against another provider's measurement and could win by accident.

`HeightMethod` maps onto the Phase 1 `HeightQuality` for the legacy field:
`authoritative-lod -> surveyed`, `explicit-tag -> explicit`,
`geometry-derived -> derived`, `levels -> levels`, `type-inference -> inferred`,
`fallback-constant -> default`.

## Deduplication policy

`conflateBuildings` groups candidates that describe the same real building.
Grouping is a union-find over two passes, in this order:

1. **Trusted cross-reference.** A candidate naming another provider's id for the
   same feature (Overture's `sources[].record_id` pointing at an OSM way) is
   stronger evidence than any amount of overlap, and is applied first.
2. **Geometry.** Footprint IoU >= `0.6` **and** centroid distance <= `25 m`.

Two candidates are never merged, whatever their overlap, when:

- **they come from the same provider** — a provider does not duplicate itself,
  and two records it kept apart (two wings, two neighbours) were kept apart on
  purpose;
- **one is a building part and the other is not** — a `BuildingPart` sits inside
  its parent and always scores a high IoU against it. That is containment, not
  identity; merging would erase a stepped building's real silhouette. A CityJSON
  `Building` that carries both its own geometry and `BuildingPart` children
  therefore becomes two obstacles, and each says so in its own
  `footprintQuality.assumptions` ("BuildingPart of X" / "has BuildingPart
  children (X)"), because dropping either one would be worse: dropping the parts
  flattens a stepped building, and dropping the envelope can lose a building
  outright when its parts cover only part of it.

The whole policy is biased against false merges. Merging two terraced houses
silently deletes a real shadow caster — an invisible, wrong answer. Failing to
merge a duplicate draws one building twice in the same place — visible and
nearly harmless. Every threshold refuses when unsure.

Overlap is measured by sampling a fixed grid over the *intersection* of the two
bounding boxes, with the union taken from exact shoelace areas, rather than by
polygon clipping: two footprints sharing only a party wall score 0 because a
shared boundary has no area, and a re-digitised copy of the same outline scores
> 0.9. The two populations are so far apart that the sampling error is
irrelevant to the decision.

## Field-level selection

Selection is per field, not per record. The best footprint and the best height
may come from different providers.

| Field | Order |
| --- | --- |
| footprint | best `DataQualityLevel`, then provider trust, then candidate id |
| height | best `HEIGHT_METHOD_RANK`, then provider trust, then candidate id; blanket default if no candidate has one |
| roof | known shape over unknown, then quality level, then provider trust, then candidate id |

`baseHeight` comes from whichever candidate won the height, so base and roof
stay consistent, and `roofHeight = baseHeight + height.value`.

Provider trust (`cityjson`, `overture`, `osm` by default) **only breaks exact
ties**. It never overrides a quality level, so a better OSM height still beats a
worse CityJSON one.

Selection is deterministic: candidates are sorted by id before anything else,
union-find merges toward the lower index, groups are emitted in ascending root
order, and every tie has an explicit rule. Same candidates in, byte-identical
buildings out, whatever order the providers answered in.

## Conflicts

Conflicting providers are never silently averaged.

- **Clear quality winner** — the winner is used and the alternatives are kept in
  `BuildingObstacle.conflicts[].alternatives`.
- **Similar-quality conflict** — resolved by the documented deterministic policy
  (trust order, then id) and recorded as a `SourceConflict` whose `reason` names
  the clause that decided it. The selected value's `DataQualityResult` also
  gains the `provider-conflict` issue, so the disagreement travels with the
  number rather than sitting in a side channel.
- **Insufficient confidence** — the best usable candidate is still returned, with
  the limitation stated.

A conflict is a data-quality fact, not an operational error. Thresholds: a
footprint disagreement is recorded below IoU `0.9`; a height disagreement is
recorded when the values differ by more than `max(2 m, 15%)`.

## Terrain

`TerrainRef` now requires `model: "DTM" | "DSM" | "unknown"`, and carries
optional `verticalDatum`, `version` and `quality`.

The DTM/DSM distinction is scientifically load-bearing: a **DSM already contains
buildings and vegetation**, so sampling one as "ground" while also extruding
separate building obstacles double-counts them. A consumer that cannot tell the
two apart cannot avoid that error, which is why the field is mandatory rather
than optional.

The caveat is carried, not just displayed. `@opensun/terrain` authors the
wording once, in `buildDemQuality`, and `prepareScene` forwards every terrain
quality assumption into the analysis `limitations`, so a shadow or exposure
answer computed from a DSM — or from a mosaic whose surface is unclassified —
says so in its own result. With no DEM at all, the result instead carries "no
DEM supplied: the terrain horizon was not evaluated…".

`resolutionMetres` is the **actual** ground resolution of the loaded grid at its
zoom and latitude, not the dataset's nominal figure.

## Vegetation

`VegetationObstacle` gains `kind`, `crownDiameterMetres`, `leafType` and
`quality`. Transmission quality is capped at `inferred` and always carries the
`approximate-transmission` issue: nothing in OSM states canopy transmissivity,
so every transmission value in this system is an assumption, and the assumption
string names its actual provenance (or says plainly that it has none).
