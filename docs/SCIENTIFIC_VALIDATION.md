# Scientific validation — `@opensun/solar`

Status: **VERIFIED** (measured, reproducible, numbers below produced by the committed
test run, not by estimate).

## 1. Algorithm

`packages/solar/src/index.ts` implements the **NREL Solar Position Algorithm (SPA)**:

> I. Reda and A. Andreas, *Solar Position Algorithm for Solar Radiation Applications*,
> NREL/TP-560-34302, National Renewable Energy Laboratory, rev. January 2008.

The code follows the published step list (§3.1 … §3.14) and was written from the paper,
not ported from any implementation. The periodic-term tables in
`packages/solar/src/spa-tables.ts` are the paper's published coefficient tables
(Table A4.2 — truncated VSOP87 for L, B, R; Table A4.3 — the 1980 IAU nutation series).

**These tables are NOT an independent transcription.** They were extracted mechanically
from [pvlib-python](https://github.com/pvlib/pvlib-python) source (BSD-3-Clause,
Copyright (c) pvlib-python contributors) by `validation/pvlib/dump_tables.py`, which
emits `spa-tables.ts` verbatim from pvlib's arrays — re-running the script reproduces the
file byte-for-byte. The values are published scientific constants rather than algorithm
code, and pvlib's BSD-3-Clause terms are satisfied by attribution; the licence block lives
in `THIRD_PARTY_NOTICES.md` and the provenance is repeated in the file header. Only the
*tables* come from pvlib — every algorithm step in `index.ts` was written from the paper.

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
| `latitude`, `longitude` | WGS84 **degrees** — the only degree-valued inputs, per AGENTS.md ("degrees only at UI/API edges"). Latitude is range-checked to [−90, 90]; **any finite longitude is accepted** and wrapped modulo 360°, because the hour angle is computed mod 360 and −181°, 179° and 539° are the same meridian. Non-finite inputs and out-of-range latitudes throw `RangeError`. |
| `timestamp` | UTC epoch **milliseconds** |
| `azimuth` | **radians**, 0 = geographic North, increasing **clockwise**, range [0, 2π) |
| `altitude` | **radians** above the horizon, **geometric — no refraction** |
| `apparentAltitude(altitude, …)` | separate exported function returning the refraction-corrected altitude in radians (defaults 1013.25 hPa, 12 °C). Geometric and apparent values are never mixed silently. |
| `directionENU` | unit vector toward the sun, local East-North-Up |
| `directionECEF` | the same vector rotated into earth-centred earth-fixed axes |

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
./venv/bin/python validation/pvlib/dump_tables.py             # rewrites packages/solar/src/spa-tables.ts
```

`validation/pvlib/requirements.txt` pins the exact environment used. It matters: a
different pvlib release would silently change *both* `reference.json` and the extracted
coefficient tables in `spa-tables.ts`. Regenerating with the pinned versions reproduces
both files byte-for-byte.

What is enforced by the suite, and what is not. The suite has no Python environment, so:

- **Enforced:** the coefficient tables' *values*, numerically, by
  `reference.test.ts` (629 pvlib cases at 5e-4 deg) — a coefficient change that matters
  moves a result and fails there. Also enforced by `pins.test.ts`: the pvlib/pandas
  versions *recorded in* `reference.json` must equal the pins, `spa-tables.ts` must export
  exactly the tables `dump_tables.py` writes, every row must be a finite tuple of the
  generator's arity, and the dominant L0 term must be the published one.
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
- `validation/pvlib/dump_tables.py` — regenerates `spa-tables.ts`.
- `validation/pvlib/requirements.txt` — pinned pvlib / pandas / numpy / scipy versions.
- `validation/pvlib/reference.test.ts` — the assertions.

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
`validation/pvlib/reference.test.ts`. **They must never be relaxed to make an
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
| T6 | `‖directionENU‖`, `‖directionECEF‖`, and ENU↔azimuth/altitude and ECEF↔ENU round-trips | **1×10⁻¹²** |
| T7 | `deltaT()` vs the Espenak & Meeus expressions evaluated by hand (2000, 2003.8, 2024.04, 2050) | **0.01 s** |
| T8 | `deltaT()` vs the observed IERS ΔT for 2024 (≈69.2 s) — bounds the extrapolation drift we tolerate | **5 s** (≈2×10⁻⁴° of sun position) |

Azimuth near the zenith (T2's 85° guard): azimuth is mathematically ill-conditioned when
the sun is overhead — an arbitrarily small position difference produces a large azimuth
difference. Those cases are excluded from the *raw azimuth* bound only; they are still
fully covered by T1 and by the angular-separation bound T3, which has no such degeneracy.

## 4. Measured results

`npx tsc -b packages/solar --force && npx vitest run packages/solar validation` —
**26 tests passed** (17 unit + 9 validation), 629 reference cases.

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

**What this does and does not prove.** It proves this TypeScript code reproduces the NREL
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
`packages/solar/src/index.test.ts`.

## 6. Licensing / attribution

- Original code: Apache-2.0 (this repository) — every SPA algorithm step in
  `packages/solar/src/index.ts`.
- The SPA itself is a published algorithm (NREL/TP-560-34302); the coefficient tables are
  published scientific constants.
- **pvlib-python** is BSD-3-Clause, Copyright (c) pvlib-python contributors
  (https://github.com/pvlib/pvlib-python), used here for two distinct things:
  1. generating the reference data in `validation/pvlib/reference.json` (reference-data
     use, explicitly permitted by AGENTS.md); and
  2. supplying the SPA coefficient tables shipped in `packages/solar/src/spa-tables.ts`,
     which are copied out of pvlib source by `dump_tables.py`. This is data extraction
     from a BSD-3-Clause work and requires the licence notice to travel with it — the
     notice block lives in `THIRD_PARTY_NOTICES.md`.

  No pvlib algorithm code is present in this repository.
- ΔT polynomials: Espenak & Meeus, published by NASA GSFC (public domain US Government
  work).

## 7. How to re-verify

```sh
npx tsc -b packages/solar
npx vitest run packages/solar validation
```

pvlib is **not** required to run the tests — the reference table is committed. pvlib is
only needed to regenerate it.

## 8. Scene-level reference fixtures

Sections 1–7 cover sun position alone. The geometry, terrain and exposure layers are
pinned separately by `validation/reference-scenes/`, which asserts hand-derived
invariants rather than snapshots of engine output. A snapshot would pass forever and
prove nothing; every expectation below is computable on paper.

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
| `terrain horizon march truncated at N m of M m requested (...)` | The ray march leaves DEM coverage, at the instant queried OR at any sample across the day's exposure window | The horizon beyond N m is unknown, not "clear". Reported, never assumed empty. `pointExposure` accumulates this from every sample, not just `sunnyNow` — a truncation found only at 9am still shows on the day's total |
| `shadows are projected onto one flat plane at H m` (+ `(ground elevation at the scene origin)` when `planeHeight` was not given explicitly) `; on sloped terrain the shadow lands at the wrong height away from the origin` | Any DEM-backed scene | Shadow position is exact only where ground equals the plane's elevation |
| Sampling interval | Every exposure result | Each sun/shade edge carries up to ±(interval/2); the interval is always displayed |
| `heightQuality` below `surveyed` | Most OSM buildings | Shadow length is only as good as the guessed height; the tier is always shown |
