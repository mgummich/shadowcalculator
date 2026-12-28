# OpenSun Data Model

`crates/data-model` (`opensun-data-model`) is the authoritative normalised world model in Rust.
Providers converge here; everything downstream consumes these types and trusts them.

## Units and frames

| Quantity | Representation in this model |
| --- | --- |
| Length / height | metres |
| Angles | radians |
| Time | UTC epoch milliseconds |
| Geometry coordinates | **WGS84 lon/lat degrees** (GeoJSON), in `Position` and `SceneOrigin` |

The model stores geographic coordinates, not metres. The local ENU metric frame
is a downstream projection performed in `crates/geometry` (`opensun-geometry`), anchored at
`Scene.origin`; no ENU value is ever stored here. Degrees appear only in
coordinates — every other angle downstream is radians.

Heights are metres above ground, not above the ellipsoid: `base_height` is the
ground-relative bottom of the obstacle, `roof_height` / `top_height` its top.
Ground elevation itself comes from the DEM identified by `Scene.terrain`.

## Types

Geometry (hand-written minimal GeoJSON subset, no external geo dependency):
`Position`, `Footprint`, `Geometry`.
`Position` is `Vec<f64>` holding `[lon, lat]` or `[lon, lat, altitude]`;
boundary validators enforce the length (`2` or `3`), finiteness, and lon/lat ranges.
Polygon rings are outer-first, closed, `>= 4` positions and `>= 3` distinct positions.

- `BuildingObstacle` — `footprint` (`Polygon` | `MultiPolygon`), `base_height`,
  `roof_height`, `height_quality`, `source`, plus provenance (`quality`,
  `height_method`, `roof`, `conflicts`, `merged_from`).
- `VegetationObstacle` — `geometry`, `base_height`, `top_height`,
  `transmission.direct` (`0..=1` fraction of the direct beam passing through the
  canopy), optional `phenology`, `source`, plus canopy metadata (`kind`,
  `crown_diameter_metres`, `leaf_type`, `quality`).
- `Scene` — `origin` (lon/lat, the anchor a consumer projects ENU from),
  `buildings`, `vegetation`, optional `terrain: TerrainRef` (`provider`,
  `dataset_id`, `resolution_metres`, `model`, `vertical_datum`, `version`, `quality`).
  `TerrainRef` identifies the DEM only; elevation grids live in `crates/terrain`.
- `Source` — `{ provider, source_id }`. Travels with every obstacle to the UI.

`Scene`, `SceneOrigin`, and `TerrainRef` have no JSON validator by design: a scene is
assembled inside the application from obstacles that already passed the boundary
validators. User-supplied origins from URL query strings are validated strictly at
the URL boundary in `crates/opensun-web/src/params.rs` (`parse_params_with_fallback`).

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
data-quality section below), so this field and `quality.height.level` cannot disagree about
the same value.

A value is never upgraded downstream. The validator applies **no** fallback: a
provider that guesses must say so by passing `inferred` or `default`, and input
without a valid `heightQuality` is rejected as `malformed-input`.

## Failure model

```rust
pub enum Failure {
    MalformedInput { detail: String, source: Option<String> },
    ProviderUnavailable { detail: String, provider: String },
    UnsupportedCapability { detail: String },
    DataLimitation {
        detail: String,
        marched_metres: Option<f64>,
        max_distance_metres: Option<f64>,
    },
}

pub type OpenSunResult<T> = Result<T, Failure>;
```

`marched_metres` / `max_distance_metres` are set only on a terrain-march truncation
(`TerrainHorizon::truncation`), as `f64`, so a caller collapsing many
per-azimuth truncations into one summary line never has to parse `detail`.

Expected domain/boundary failures return `Err(Failure)`; programming errors use assertions/panics.
`opensun-data-model` boundary validators emit `Failure::MalformedInput`; the other variants belong
to providers and engines.

## Validation boundary

Validate at the boundary, once: raw external GeoJSON/JSON `serde_json::Value` -> obstacle.

```rust
pub fn parse_building_obstacle(input: &Value) -> OpenSunResult<BuildingObstacle>
pub fn parse_vegetation_obstacle(
    input: &Value,
    quality_override: Option<VegetationQuality>,
) -> OpenSunResult<VegetationObstacle>
pub fn parse_polygon_rings(coords: &Value, at: &str) -> OpenSunResult<Vec<Vec<Position>>>
pub fn parse_footprint_value(input: &Value, at: &str) -> OpenSunResult<Footprint>
```

`parse_polygon_rings` and `parse_footprint_value` are the single shared implementation of the ring
rules (closed, `>= 3` distinct positions, `2`–`3` finite in-range numbers), reused directly by
`opensun-provider-overture`. Everything else in `crates/data-model/src/validate.rs` is internal.

Rejected, with `detail` naming the offending field path: non-object input;
missing, blank or whitespace-only `id`, `source.provider` or `source.sourceId`
(accepted strings are stored trimmed); missing or non-finite heights; a top at or
below its base; missing or unknown `heightQuality`; malformed optional `quality`;
unsupported geometry type (including `Point` as a building footprint); empty
polygon/multipolygon coordinates; rings shorter than 4 positions, unclosed, or
with fewer than 3 distinct positions; positions that are not 2 or 3 finite numbers;
longitude outside ±180 or latitude outside ±90; `LineString` with fewer than 2
positions; `transmission.direct` outside `0..=1`; non-integer or out-of-range
day-of-year; a half-specified leaf-on window.

Not checked, deliberately:

- Ring winding order, self-intersection and hole containment.
- Zero-area rings that are not caught by the distinct-position rule — a
  collinear ring such as `[[0,0],[1,1],[2,2],[0,0]]` has 3 distinct positions and
  is accepted. Area and collinearity are `crates/geometry`'s concern.
- Height magnitude: `roofHeight: 1e12` is accepted. Plausibility filtering needs
  provider-specific knowledge (typical storey heights, dataset quirks) and
  belongs in the provider, which can also record the outcome in `heightQuality`.

These are only worth moving here if a consumer proves it needs them at the
boundary.

Everything past these functions is normalised and trusted — engines and the
renderer must not re-check it.

---

# Data quality, provenance and the provider pipeline

## The pipeline

```
raw provider data
  -> validate            (at the provider boundary, once)
  -> normalized candidate (BuildingCandidate — metres, WGS84, validated geometry)
  -> identity / dedup     (conflate_buildings)
  -> field-level selection
  -> final OpenSun feature (BuildingObstacle)
```

Provider-specific schemas stop at the provider crate (`crates/provider-*`). Nothing downstream of a
`BuildingCandidate` knows what Overpass, Overture or CityJSON look like, and
analysis and rendering only ever see normalized world-model types.

## Quality dimensions are separate

`crates/data-model/src/quality.rs` defines `DataQualityLevel`,
`DataQualityIssue`, `DataSourceRef` and `DataQualityResult` exactly as
`AGENTS.md` specifies. A building carries `BuildingQuality { footprint, height,
roof }` and vegetation carries `VegetationQuality { geometry, height,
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

`HeightMethod::level()` is the authority: a provider may not hand-pick a level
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

`HeightMethod` maps onto `HeightQuality` for the top-level summary field:
`authoritative-lod -> surveyed`, `explicit-tag -> explicit`,
`geometry-derived -> derived`, `levels -> levels`, `type-inference -> inferred`,
`fallback-constant -> default`.

## Deduplication policy

`conflate_buildings` (`crates/analysis/src/conflate.rs`) groups candidates that describe the same real building.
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
| height | best `HeightMethod::rank()`, then provider trust, then candidate id; blanket default if no candidate has one |
| roof | best `DataQualityLevel`, then surveyed `faces_3d`, then known `RoofShape` over unknown, then provider trust, then candidate id |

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

The caveat is carried, not just displayed. `opensun-terrain` authors the
wording once, in `build_dem_quality`, and `prepare_scene` forwards every terrain
quality assumption into the analysis `limitations`, so a shadow or exposure
answer computed from a DSM — or from a mosaic whose surface is unclassified —
says so in its own result. With no DEM at all, the result instead carries "no
DEM supplied: the terrain horizon was not evaluated…".

`resolution_metres` is the **actual** ground resolution of the loaded grid at its
zoom and latitude, not the dataset's nominal figure.

## Vegetation

`VegetationObstacle` gains `kind`, `crownDiameterMetres`, `leafType` and
`quality`. Transmission quality is capped at `inferred` and always carries the
`approximate-transmission` issue: nothing in OSM states canopy transmissivity,
so every transmission value in this system is an assumption, and the assumption
string names its actual provenance (or says plainly that it has none).

---

# Deciduous phenology, oriented surfaces, clear-sky irradiance, and static file import

## Deciduous phenology evaluation (`opensun-shadow-cpu`)

When `VegetationObstacle.phenology` (`[leafOnStart, leafOnEnd)`, UTC day-of-year `1..=366`,
wrapping year turn when `leafOnEnd < leafOnStart` and empty when `leafOnStart == leafOnEnd`) is
present:

- Inside the leaf-on window: `transmission.direct` applies directly.
- Outside the leaf-on window (leaf-off): bare-crown transmissivity
  `max(transmission.direct, LEAF_OFF_TRANSMISSION)` (`0.55`, Konarska et al. 2014 urban deciduous
  winter range `0.43–0.58`) applies, and a `data-limitation` assumption naming the window and
  assumed bare-crown transmission is attached whenever a beam intersects that canopy.
- When evaluated at bare `SunAngles` with no calendar timestamp: leaf-on `transmission.direct` is
  used and a `data-limitation` states that phenology could not be evaluated without a date.

## Oriented receiving surfaces (`SurfaceOrientation`)

Any point query, daily exposure, or annual exposure may specify an outward planar
`SurfaceOrientation { tilt_rad, azimuth_rad }` (`tilt_rad` in `[0, π]` from horizontal; `azimuth_rad`
clockwise from North, matching solar azimuth):

- Outward unit ENU normal: `(sin(tilt) * sin(az), sin(tilt) * cos(az), cos(tilt))`.
- When `tilt_rad > 0` and `cos_incidence = s_ENU · n_ENU <= SELF_SHADE_COS_EPS` (`1e-12`, matching
  `EPS_DIR` so exact 90° grazing self-shades deterministically) while the sun is above the geometric
  horizon, the surface self-shades (`Occlusion::SurfaceSelfShaded { cos_incidence }`,
  `attenuation = 0`, `direct_irradiance_wm2 = 0`).

## Clear-sky direct beam irradiance & annual exposure

- `SunPosition.earth_sun_distance_au` exposes the NREL SPA §3.2 VSOP87 orbital radius vector `R` (AU).
- `opensun-solar::irradiance` computes extraterrestrial normal irradiance `E_0n = 1361 / R²`,
  ICAO barometric pressure ratio `p(h) / p0`, Kasten & Young (1989) pressure-corrected absolute
  optical air mass `AM_a = AM_r * (p(h) / p0)`, Ineichen & Perez (2002 + Erratum 73(4), 312)
  clear-sky GHI & Direct Normal Irradiance (`DNI`, including the `bnci_2` empirical GHI cap; default
  Linke turbidity `T_L = 3.0`), and Plane-of-Array direct beam irradiance
  `POA = attenuation * DNI * max(0, cos_incidence)` (`W/m²`).
- `Exposure` integrates `direct_irradiation_wh_per_m2` by the midpoint rule (`analyze_point` samples
  `288` interior 5-minute midpoints across the 24 h solar day so polar day integrates to `24.0 h`
  exact, matching `analyze_annual`).
- `annual_exposure` / `analyze_annual` evaluates either 12 monthly representative solar days
  (15th of each month scaled by month day count) or all `365`/`366` days of the year plus the four
  astronomical cardinal days, reusing `PreparedScene` once and surfacing the clear-sky and
  representative-day scaling assumptions in `limitations`.

## User file import boundary (`import_provider_json`)

`opensun-analysis::import_provider_json` accepts raw JSON text supplied at the UI file-import
boundary, detects CityJSON (`type == "CityJSON"`), Overture (`FeatureCollection` or row array), or
Overpass (`elements[]`), validates via the corresponding provider crate, retains the normalized
`BuildingCandidate` list on `LoadedScene.candidates`, and conflates losslessly across sequential
multi-provider imports through `conflate_buildings`.

---

# 3D LoD2 roofs, Krüger UTM/ETRS89 CRS, terrain-draped shadows, SVF/GTI/PVWatts, and 2D spatial grids with WebGPU parity

## Geodetic UTM & ETRS89 CityJSON reprojection (`opensun-provider-cityjson::crs`)

In addition to geographic WGS84 (`EPSG:4326`, `EPSG:4979`, `OGC:CRS84`), `parse_cityjson` supports
verified closed-form 6th-order Krüger (1912) / Karney (2011) Transverse Mercator reprojection for:

- **ETRS89 / UTM zones 28N–38N** (`EPSG:25828..=25838`, GRS80 ellipsoid), recording the explicit
  provenance assumption on `footprint_quality.assumptions` that ETRS89 is treated as coincident
  with the WGS84 ensemble (`< 1 m` tectonic offset, IOGP EPSG transform 1149).
- **WGS 84 / UTM zones 1N–60N & 1S–60S** (`EPSG:32601..=32660`, `EPSG:32701..=32760`).

UTM vertices outside `[100_000, 900_000] m` Easting or `[0, 10_000_000] m` Northing fail at the
boundary with `Failure::MalformedInput`; unverified national/compound CRSs (`EPSG:27700`,
`EPSG:7415`, etc.) continue to fail loudly with `Failure::UnsupportedCapability`.

## Surveyed 3D LoD2 roof surfaces & terrain-draped shadows

- `RoofResult.faces_3d` carries surveyed 3D roof surface rings (`[lon, lat, height_above_base_m]`)
  extracted from pitched CityJSON LoD >= 2 `RoofSurface` boundaries (`ridge_height > eaves`, with
  `AuthoritativeLod` eaves geometry taking rank-5 precedence over `attributes.measuredHeight`).
  Scalar-only roof tags from OSM/Overture leave `faces_3d` empty rather than inventing ridge
  orientations, and `conflate_buildings` retains `faces_3d` only when `footprint`, `height`, and
  `roof` all share the same winning candidate.
- `opensun-geometry::roof3d` triangulates 3D roof faces via ear-clipping onto the dominant Newell
  normal plane, intersects rays via double-sided Möller–Trumbore + vertical gable curtains down to
  `eaves`, and projects 3D roof shadows with exact shadow-visibility duality.
- `ProjectedShadowsOptions { drape_on_terrain: true, .. }` subdivides long obstacle edges (`<= 25 m`)
  and marches/bisects shadow rays onto the bilinear DEM surface (`< 1e-4 m` vertical refinement),
  falling back to the origin datum plane with a `DataLimitation` only if a ray leaves DEM coverage.

## Hemispherical Sky View Factor (`SVF`), Hay-Davies `GTI`, and NREL PVWatts v5 yield

- `opensun-shadow-cpu::sky_view_factor` integrates upper-hemisphere visibility (`svf_horizontal`,
  `svf_surface`, `ground_view_factor`) across terrain horizons, 3D buildings/roofs, and seasonal
  deciduous canopy transmissivity using exact horizontal band weights $\sin^2\alpha_{j+1} - \sin^2\alpha_j$.
- `opensun-solar::global_tilted_irradiance` derives clear-sky `DHI = max(0, GHI - DNI * sin(alt))`
  and combines direct POA beam, Hay & Davies (1980) circumsolar diffuse, `svf_surface`-masked
  isotropic sky diffuse, and shaded-ground albedo reflection (`DEFAULT_ALBEDO = 0.20`) into
  Global Tilted Irradiance (`GTI`, satisfying horizontal unobstructed closure `GTI == GHI`).
- `pv_yield_kwh_from_irradiation_wh` computes specific and array PV yield (`kWh/kWp`, NREL PVWatts
  v5 `14%` default system loss).

## 2D spatial heatmap grid & WebGPU parity (`opensun-shadow-cpu::grid`, `opensun-shadow-gpu`)

- `spatial_exposure_grid` evaluates row-major 2D spatial grids (`<= 4096` cells) of
  `direct_sun_hours`, `direct_irradiation_wh_per_m2`, `global_irradiation_wh_per_m2`,
  `svf_horizontal`, and `svf_surface`.
- `opensun-shadow-gpu` packs scene prisms, courtyard holes, 3D roof triangles, active sun rays, and
  resampled ENU DEM heights into 16-byte-aligned `u32`/`f32` uniform and storage buffers for
  `SPATIAL_GRID_WGSL` (`@workgroup_size(64)`).
- `opensun-analysis::analyze_spatial_grid` always validates WebGPU output against the authoritative
  CPU reference via `validate_gpu_parity` (`GpuParityTolerance`), falling back automatically to
  deterministic CPU values whenever WebGPU is unavailable, errors, or exceeds tolerance.
