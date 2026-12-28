# Scientific validation — `opensun-solar` & `opensun-shadow-cpu`

Status: **VERIFIED** (measured, reproducible in Rust via `cargo test -p opensun-validation`).

## 1. Algorithm

`crates/solar/src/lib.rs` implements the **NREL Solar Position Algorithm (SPA)**:

> I. Reda and A. Andreas, *Solar Position Algorithm for Solar Radiation Applications*,
> NREL/TP-560-34302, National Renewable Energy Laboratory, rev. January 2008.

The code follows the published step list (§3.1 … §3.14) and was written from the paper,
not ported from any implementation. The periodic-term tables in
`crates/solar/src/spa_tables.rs` are the paper's published coefficient tables
(Table A4.2 — truncated VSOP87 for L, B, R; Table A4.3 — the 1980 IAU nutation series).

**These tables are NOT an independent transcription.** They were extracted mechanically
from [pvlib-python](https://github.com/pvlib/pvlib-python) source (BSD-3-Clause,
Copyright (c) pvlib-python contributors) by `validation/pvlib/dump_tables.py`, which
emits `crates/solar/src/spa_tables.rs` verbatim from pvlib's arrays — re-running the script reproduces the
file byte-for-byte. The values are published scientific constants rather than algorithm
code, and pvlib's BSD-3-Clause terms are satisfied by attribution; the licence block lives
in `THIRD_PARTY_NOTICES.md` and the provenance is repeated in the file header. Only the
*tables* come from pvlib — every algorithm step in `crates/solar/src/lib.rs` was written from the paper.

**Stated accuracy of the algorithm** (from the NREL paper): ±0.0003° in solar zenith
and azimuth angle for the years −2000 to 6000. That is the algorithm's claim; §4 is this
implementation's *measured* agreement with an independent implementation of it.

### Deliberate simplifications (with their measured cost)

| Simplification | Effect |
| --- | --- |
| Observer elevation fixed at 0 m (the API takes no elevation) | changes topocentric position by < 1×10⁻⁴° for elevations below 3000 m — it only enters the parallax term |
| ΔT from the Espenak & Meeus polynomials ([NASA GSFC](https://eclipse.gsfc.nasa.gov/SEcat5/deltatpoly.html)) rather than measured IERS bulletins | the polynomial extrapolates past ~2015 and reads 73.90 s for 2024.04 where the observed ΔT is ≈69.2 s — a 4.7 s error. ΔT enters only the ephemeris time of the Earth's orbital position, not sidereal time, so this displaces the sun by ≈2×10⁻⁴°. Measured: substituting a constant 69 s moves no reference case by more than 5×10⁻⁴°. |
| No Δ-UT1 term | bounded by \|UT1−UTC\| < 0.9 s ⇒ < 0.004° of Earth rotation; included in no tolerance below because the reference uses the same convention |

### Conventions (also documented at the API boundary)

| Quantity | Unit / convention |
| --- | --- |
| `latitude`, `longitude` | WGS84 **degrees** — the only degree-valued inputs, per AGENTS.md ("degrees only at UI/API edges"). Latitude is range-checked to [−90, 90]; **any finite longitude is accepted** and wrapped modulo 360°, because the hour angle is computed mod 360 and −181°, 179° and 539° are the same meridian. `try_get_sun_position` returns `Err` (and `get_sun_position` panics) on non-finite inputs or out-of-range latitudes. |
| `timestamp` | UTC epoch **milliseconds** (`f64`) |
| `azimuth` | **radians**, 0 = geographic North, increasing **clockwise**, range [0, 2π) |
| `altitude` | **radians** above the horizon, **geometric — no refraction** |
| `earth_sun_distance_au` | Earth–Sun orbital radius vector `R` in **astronomical units (AU)** from SPA §3.2 |
| `apparent_altitude(altitude, …)` | separate exported function returning the refraction-corrected altitude in radians (defaults 1013.25 hPa, 12 °C). Geometric and apparent values are never mixed silently. |
| `direction_enu` | unit vector toward the sun, local East-North-Up |
| `direction_ecef` | the same vector rotated into earth-centred earth-fixed axes |

## 2. Reference data — how it was produced

Reference: **pvlib-python 0.15.2**, `pvlib.solarposition.spa_python`
(BSD-3-Clause), an independent implementation of the same NREL SPA, plus
`pvlib.solarposition.sun_rise_set_transit_spa` to locate the sunrise / solar-noon /
sunset instants. No reference number in this repository was written by hand or invented.

Reproduce exactly:

```sh
python3 -m venv venv
./venv/bin/pip install -r validation/pvlib/requirements.txt   # pvlib 0.15.2, pandas 3.0.5, numpy 2.5.3
./venv/bin/python validation/pvlib/generate_reference.py      # writes validation/pvlib/reference.json
./venv/bin/python validation/pvlib/dump_tables.py             # rewrites crates/solar/src/spa_tables.rs
```

`validation/pvlib/requirements.txt` pins the exact environment used. It matters: a
different pvlib release would silently change *both* `reference.json` and the extracted
coefficient tables in `crates/solar/src/spa_tables.rs`. Regenerating with the pinned versions reproduces
both files byte-for-byte.

What is enforced by the suite, and what is not. The suite has no Python environment, so:

- **Enforced:** the coefficient tables' *values*, numerically, by
  `crates/validation/src/pvlib.rs` (629 pvlib cases at 5e-4 deg) — a coefficient change that matters
  moves a result and fails there. Also enforced by `pvlib.rs`: the pvlib/pandas
  versions *recorded in* `reference.json` must equal the pins in `requirements.txt`,
  `crates/solar/src/spa_tables.rs` must define the exact tables `dump_tables.py` writes,
  every row must be a finite tuple of the generator's arity, and the dominant `L0` term must be the published one.
- **Not enforced:** byte-identity with a fresh `dump_tables.py` run, which needs the pinned
  Python environment. The numeric check above is what makes that gap tolerable: a byte
  change that cannot affect any of the 629 results cannot affect an answer either.

Committed artefacts:

- `validation/pvlib/generate_reference.py` — generator (deterministic; the random sweep
  uses the fixed seed 20240229).
- `validation/pvlib/reference.json` — **629 cases**, each with site, UTC instant, epoch
  milliseconds, azimuth (deg, from north, clockwise), geometric elevation (deg) and
  apparent elevation (deg at 1013.25 hPa / 12 °C). The file header records the pvlib and
  pandas versions, ΔT convention, observer altitude and refraction parameters.
- `validation/pvlib/dump_tables.py` — regenerates `crates/solar/src/spa_tables.rs`.
- `validation/pvlib/requirements.txt` — pinned pvlib / pandas / numpy / scipy versions.
- `crates/validation/src/pvlib.rs` — the Rust validation assertions.

### Case coverage (all required classes present, asserted by a test)

| Class | Cases | Sites |
| --- | --- | --- |
| `equator` | 165 | Quito (0.0°), Nauru (−0.52°), Singapore (1.35°) |
| `mid-latitude` | 55 | Freiburg 48.00° N |
| `high-latitude` | 51 | Tromsø 69.65° N |
| `southern-hemisphere` | 110 | Sydney −33.87°, Ushuaia −54.80° |
| `polar-day` | 24 | Tromsø, 2024-06-21, hourly — sun never sets |
| `polar-night` | 24 | Tromsø, 2024-12-15, hourly — sun never rises |
| `sweep-2000-2050` | 200 | random lat/lon/instant across the whole 2000–2050 target window |

Every site is sampled on all four **seasons** (2024 equinoxes and solstices) and on the
**leap-year date 2024-02-29**, at **sunrise**, **solar noon** and **sunset** (computed by
pvlib, skipped where they do not exist — polar day/night), plus 3-hourly through each day
so polar day and polar night are covered without rise/set events.

## 3. Tolerances — declared before measuring

These were fixed before any comparison was run and are constants at the top of
`crates/validation/src/pvlib.rs`. **They must never be relaxed to make an
implementation pass.** The task target is better than 0.01°; these are 20× tighter,
because two correct implementations of the same algorithm must agree far more closely
than the algorithm's own accuracy.

| # | Quantity | Tolerance |
| --- | --- | --- |
| T1 | geometric elevation vs pvlib, max abs | **0.0005°** |
| T2 | azimuth vs pvlib, max abs, for cases with elevation ≤ 85° | **0.0005°** |
| T3 | great-circle separation of the two sky directions, all cases | **0.0005°** |
| T4 | apparent (refracted) elevation vs pvlib, max abs | **0.0005°** |
| T5 | NREL published example (§5), azimuth and apparent zenith | **0.001°** |
| T6 | `‖direction_enu‖`, `‖direction_ecef‖`, and ENU↔azimuth/altitude and ECEF↔ENU round-trips | **1×10⁻¹²** |
| T7 | `delta_t()` vs the Espenak & Meeus expressions evaluated by hand (2000, 2003.8, 2024.04, 2050) | **0.01 s** |
| T8 | `delta_t()` vs the observed IERS ΔT for 2024 (≈69.2 s) — bounds the extrapolation drift we tolerate | **5 s** (≈2×10⁻⁴° of sun position) |

Azimuth near the zenith (T2's 85° guard): azimuth is mathematically ill-conditioned when
the sun is overhead — an arbitrarily small position difference produces a large azimuth
difference. Those cases are excluded from the *raw azimuth* bound only; they are still
fully covered by T1 and by the angular-separation bound T3, which has no such degeneracy.

## 4. Measured results

`cargo test -p opensun-solar -p opensun-validation` — all SPA unit tests + 629 pvlib reference cases pass.

| Case class | n | max \|Δ elevation\| | max \|Δ azimuth\| | max separation |
| --- | --- | --- | --- | --- |
| equator | 165 | 1.91×10⁻¹²° | 1.38×10⁻¹¹° | 8.5×10⁻⁷° |
| mid-latitude | 55 | 1.66×10⁻¹²° | 4.35×10⁻¹²° | 8.5×10⁻⁷° |
| high-latitude (Tromsø) | 51 | 1.25×10⁻¹²° | 2.27×10⁻¹²° | 8.5×10⁻⁷° |
| southern-hemisphere | 110 | 3.00×10⁻¹²° | 3.21×10⁻¹²° | 1.21×10⁻⁶° |
| polar-day | 24 | 9.56×10⁻¹³° | 3.52×10⁻¹²° | 8.5×10⁻⁷° |
| polar-night | 24 | 6.00×10⁻¹³° | 2.53×10⁻¹²° | 8.5×10⁻⁷° |
| sweep 2000–2050 | 200 | 5.04×10⁻¹²° | 7.99×10⁻¹²° | 8.5×10⁻⁷° |
| **overall** | **629** | **5.04×10⁻¹²°** | **1.38×10⁻¹¹°** | **1.21×10⁻⁶°** |

Max \|Δ apparent elevation\| overall: 5.00×10⁻¹²°.

The ~10⁻⁶° separation floor is `acos` round-off in the separation metric itself (acos
loses half the mantissa near zero), not a position difference — the component-wise
elevation and azimuth errors are 10⁻¹²°.

**What this does and does not prove.** It proves this Rust `f64` code reproduces the NREL
SPA to within double-precision round-off, i.e. it is a faithful implementation and
inherits the algorithm's stated ±0.0003°. It does *not* independently re-derive the
algorithm's absolute accuracy against astrometry — for that, see §5.

## 5. Absolute anchor independent of pvlib

The NREL paper's own worked example (Appendix A.5): 2003-10-17, 12:30:30 local time
(UTC−7), 39.742476° N, 105.1786° W, 820 mbar, 11 °C. Published results: topocentric
azimuth **194.34024°**, apparent (refracted) zenith **50.11162°**.

This implementation gives azimuth **194.34028°** (Δ 4×10⁻⁵°) and apparent zenith
**50.1116°** (Δ < 1×10⁻⁴°), despite two deliberate differences from the paper's setup
(observer at 0 m instead of 1830.14 m, and ΔT = 64.5 s from the polynomial instead of the
paper's fixed 67 s) — both are within the 0.001° tolerance T5. Asserted in
`crates/solar/src/lib.rs` unit tests.

## 6. Licensing / attribution

- Original code: Apache-2.0 (this repository) — every SPA algorithm step in
  `crates/solar/src/lib.rs` and clear-sky irradiance step in `crates/solar/src/irradiance.rs`.
- The SPA itself is a published algorithm (NREL/TP-560-34302); the coefficient tables are
  published scientific constants.
- **pvlib-python** is BSD-3-Clause, Copyright (c) pvlib-python contributors
  (https://github.com/pvlib/pvlib-python), used here for two distinct things:
  1. generating the reference data in `validation/pvlib/reference.json` (reference-data
     use, explicitly permitted by AGENTS.md); and
  2. supplying the SPA coefficient tables shipped in `crates/solar/src/spa_tables.rs`,
     which are copied out of pvlib source by `dump_tables.py`. This is data extraction
     from a BSD-3-Clause work and requires the licence notice to travel with it — the
     notice block lives in `THIRD_PARTY_NOTICES.md`.

  No pvlib algorithm code is present in this repository.
- ΔT polynomials: Espenak & Meeus, published by NASA GSFC (public domain US Government
  work).

## 7. How to re-verify

```sh
cargo test -p opensun-solar -p opensun-validation
```

pvlib is **not** required to run the tests — the reference table is committed. pvlib is
only needed to regenerate it.

## 8. Scene-level reference fixtures

Sections 1–7 cover sun position alone. The geometry, terrain, clear-sky irradiance,
phenology, 3D LoD2 roofs, geodetic UTM reprojection, SVF/GTI/PVWatts, and CPU/WebGPU spatial-grid
layers are pinned separately by `crates/validation/src/ref_scenes.rs` (`REF-01..REF-08`),
`crates/validation/src/ref_phase3_4.rs` (`REF-09..REF-12`), and
`crates/validation/src/ref_phase5_7.rs` (`REF-13..REF-16`), which assert hand-derived physical
invariants and literature equations rather than snapshots of engine output.

| ID | Invariant | Asserted value |
| --- | --- | --- |
| REF-01 | Level-ground shadow length is `height / tan(altitude)` | 10 m cube at 45° → exactly 10.0 m; at 30° → 17.320508075688775 m |
| REF-02 | A point crosses a building's shadow edge as the sun rises | 45° shaded (`occlusion.kind` `building`, id `B`); `atan(2)` sunny (`clear`) |
| REF-03 | A terrain ridge occludes a low sun and not a high one | 30° blocked (`terrain`), 60° clear |
| REF-04 | The engine is deterministic | Identical deep-equal output across repeated calls, exposure included |
| REF-04b | Sampling quantisation stays inside the documented bound | `\|Δh(1 min vs 10 min)\| ≤ (edges/2) × 10 min`; measured 5.0, 5.0, 4.0 min against 20, 10, 20 |
| REF-05 | OSM tags map to the right height provenance | 4 buildings, 0 failures, `explicit` 12 m / `levels` 15 m / `inferred` 12 m / `default` 8 m |
| REF-06 | Polar day and polar night are exact, not approximate | 69.65° N: 2024-06-21 → 24.0 h, `belowHorizonSamples` 0; 2024-12-21 → 0.0 h, no intervals |
| REF-07 | Southern-hemisphere azimuth convention is not mirrored | Equinox local noon within 15° of north; a building north of the point shades it, the same building south does not |
| REF-08 | The shadow plane sits on the DEM datum, not on zero | 10 m cube on 519 m ground at 45° still casts exactly 10.0 m |
| REF-09 | Oriented facades self-shade when `cos(θ_i) <= 1e-12` (`SELF_SHADE_COS_EPS`) and follow cosine projection | Vertical N/E/S/W walls (`tilt = π/2`) including exact 90° grazing self-shading, 60° south roof normal to 30° south sun (`cos = 1.0`), horizontal `tilt = 0` parity |
| REF-10 | Clear-sky Ineichen-Perez (2002 + Erratum) pressure-corrected DNI & POA irradiance obey reference values and physical laws | 10 quantitative DNI & GHI reference vectors across `{0..6000} m` & `T_L` `{1.5, 3.0, 5.5}`, `DNI * sin(alt) <= GHI`, `0 W/m²` at/below horizon, canopy linear scaling, perihelion `< 1 AU <` aphelion, polar-day `analyze_point == 24.0 h` & `analyze_annual` agreement |
| REF-11 | Deciduous phenology half-open window `[start, end)` & southern-hemisphere wrap | NH `[121, 305)` summer `0.05` shaded vs winter `0.55` bare-crown sunny + Konarska (2014) limitation; SH `[305, 121)` seasonal mirror; empty `[150, 150)` leaf-off |
| REF-12 | Metamorphic & property invariants across geometry, engine, and conflation | Shadow-visibility duality across 24×4 sky grid, shadow length strict decrease with altitude, 43-permutation multi-provider conflation invariance, `import_provider_json` order-permutation invariance, `+48° N` vs `-48° S` annual solstice reversal |
| REF-13 | 6th-order Krüger UTM/ETRS89 CityJSON reprojection & 3D LoD2 pitched-roof duality | `< 0.1 mm` forward/inverse round-trip across `EPSG:25832`, `25833`, `32631`, `32756`, `32717`; `EPSG:25832` LoD2 gabled building `9 m` ridge casts `9.0 m` shadow beyond `3 m` eaves + 12-azimuth 3D shadow-visibility duality |
| REF-14 | Sloped-DEM terrain-draped shadow projection & 3D visibility duality | Closed-form 25% upslope reach `10 / 1.25 = 8.00 m` & 25% downslope reach `10 / 0.75 = 13.333 m` (`< 3 cm`), matching sloped-ground `point_sun_visibility` |
| REF-15 | Hemispherical Sky View Factor (`SVF`), Hay-Davies `GTI`, & NREL PVWatts v5 yield | Empty horizontal `SVF = 1.0`, vertical wall `SVF = 0.5`, 35° roof `SVF = (1 + cos 35°)/2`, 45° circular courtyard `SVF ≈ cos²(45°) = 0.5`; annual PV specific yield at `48.14° N`: South 35° > Horizontal > North 90° > `50 kWh/kWp` |
| REF-16 | 2D spatial grid, CPU-vs-WGSL/GPU `f32` parity, & automatic CPU fallback | `EmulatorGpuExecutor` (`SPATIAL_GRID_WGSL` `f32` math) passes `validate_gpu_parity` (`mean_sun_hours_diff < 0.05 h`, `mean_irradiation_rel_diff < 0.01`); simulated device loss & corrupted GPU output both fall back cleanly to exact `f64` CPU reference |

Tolerances: `TOL_M` 1e-6 m and `TOL_HOURS` 1e-9 h are floating-point round-trip only,
not physics. `TOL_AZIMUTH_DEG` 15° in REF-07 covers the equation of time, since the
fixture uses mean solar noon (up to ~16 min from true solar noon).

REF-08 exists because the defect it pins shipped once: obstacles were placed on
absolute DEM ground while the shadow plane defaulted to 0, throwing every shadow by
`groundElevation / tan(altitude)` — about 287 m at a 61° sun in Munich. It was
invisible in every DEM-less fixture and every screenshot taken without terrain.

## 9. Limitations the user is shown

These are real and are surfaced in the UI rather than hidden. Never present a result
carrying one of these as full confidence.

| Limitation | When | Consequence |
| --- | --- | --- |
| `no DEM supplied: the terrain horizon was not evaluated and all heights are taken relative to a single shared ground datum` | No DEM loaded | Terrain cannot occlude; heights are relative, not absolute |
| `terrain horizon march truncated at N m of M m requested (...)` | The ray march leaves DEM coverage, at the instant queried OR at any sample across the day's exposure window | The horizon beyond N m is unknown, not "clear". Reported, never assumed empty. `point_exposure` / `point_exposure_in_window` accumulates grid-sample truncations separately from the instantaneous `now` evaluation |
| `shadows are projected onto one flat plane at H m` (+ `(ground elevation at the scene origin)` when `planeHeight` was not given explicitly) `; on sloped terrain the shadow lands at the wrong height away from the origin` | Any DEM-backed scene | Shadow position is exact only where ground equals the plane's elevation |
| Sampling interval | Every exposure result | Each sun/shade edge carries up to ±(interval/2); the interval is always displayed |
| `heightQuality` below `surveyed` | Most OSM buildings | Shadow length is only as good as the guessed height; the tier is always shown |
