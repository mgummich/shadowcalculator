#!/usr/bin/env python3
"""Generate the independent solar-position reference table for `opensun-solar` (`crates/solar`).

Reference implementation: pvlib-python (BSD-3-Clause), `pvlib.solarposition.spa_python`,
which is an independent implementation of the same published NREL SPA
(Reda & Andreas, NREL/TP-560-34302). pvlib is used here for reference DATA only:
no pvlib algorithm code is copied into this repository. The SPA coefficient tables in
crates/solar/src/spa_tables.rs ARE extracted mechanically from pvlib by
dump_tables.py - see docs/reference/third-party-notices.md and docs/explanation/scientific-validation.md.

    python3 -m venv venv && ./venv/bin/pip install -r crates/validation/fixtures/pvlib/requirements.txt
    ./venv/bin/python crates/validation/fixtures/pvlib/generate_reference.py

Writes crates/validation/fixtures/pvlib/reference.json. Deterministic: the sweep uses a fixed seed.

Conventions of the emitted data (matching the `opensun-solar` geographic boundary):
  azimuth_deg           degrees, 0 = North, clockwise
  elevation_deg         degrees, GEOMETRIC (no refraction)
  apparent_elevation_deg degrees, refracted at 1013.25 hPa / 12 C
"""
import json
import os
import random

import pandas as pd
import pvlib

PRESSURE_PA = 101325.0   # 1013.25 hPa
TEMP_C = 12.0
OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "reference.json")

# (name, case class, latitude, longitude)
SITES = {
    "equator-quito":   ("equator", 0.0, -78.4678),
    "equator-nauru":   ("equator", -0.5228, 166.9315),
    "tromso":          ("high-latitude", 69.6492, 18.9553),
    "sydney":          ("southern-hemisphere", -33.8688, 151.2093),
    "ushuaia":         ("southern-hemisphere", -54.8019, -68.3030),
    "freiburg":        ("mid-latitude", 47.9990, 7.8421),
    "singapore":       ("equator", 1.3521, 103.8198),
}

# Seasons: solstices/equinoxes (UTC dates), plus a leap day.
SEASON_DATES = [
    ("spring-equinox", "2024-03-20"),
    ("summer-solstice", "2024-06-20"),
    ("autumn-equinox", "2024-09-22"),
    ("winter-solstice", "2024-12-21"),
    ("leap-day", "2024-02-29"),
]


def position(lat, lon, times):
    """Topocentric SPA position from pvlib. delta_t=None -> Espenak & Meeus polynomial."""
    return pvlib.solarposition.spa_python(
        times, lat, lon, altitude=0.0, pressure=PRESSURE_PA,
        temperature=TEMP_C, delta_t=None,
    )


def emit(cases, name, case_class, lat, lon, times):
    if len(times) == 0:
        return
    res = position(lat, lon, times)
    for ts, row in res.iterrows():
        cases.append({
            "name": name,
            "class": case_class,
            "site": name.split("/")[0],
            "utc": ts.strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z",
            "latitude_deg": lat,
            "longitude_deg": lon,
            "timestamp_ms": int(ts.value // 1_000_000),
            "azimuth_deg": float(row["azimuth"]),
            "elevation_deg": float(row["elevation"]),
            "apparent_elevation_deg": float(row["apparent_elevation"]),
        })


def main():
    cases = []

    for site, (klass, lat, lon) in SITES.items():
        for season, date in SEASON_DATES:
            day = pd.Timestamp(date, tz="UTC")

            # Sunrise / solar transit / sunset from pvlib's SPA rise-set-transit.
            rst = pvlib.solarposition.sun_rise_set_transit_spa(
                pd.DatetimeIndex([day], tz="UTC"), lat, lon, how="numpy", delta_t=None)
            events = {
                "sunrise": rst["sunrise"].iloc[0],
                "solar-noon": rst["transit"].iloc[0],
                "sunset": rst["sunset"].iloc[0],
            }
            for ev, t in events.items():
                if pd.isna(t):
                    continue  # polar day / polar night: no rise or set on this date
                emit(cases, f"{site}/{season}/{ev}", klass, lat, lon,
                     pd.DatetimeIndex([t.round("1s")], tz="UTC"))

            # Every 3 hours through the day, so polar day/night are covered even
            # when there is no rise or set event.
            hours = pd.date_range(day, periods=8, freq="3h", tz="UTC")
            emit(cases, f"{site}/{season}/hourly", klass, lat, lon, hours)

    # Explicit polar day and polar night at Tromso (sun never sets / never rises).
    for klass, date in [("polar-day", "2024-06-21"), ("polar-night", "2024-12-15")]:
        times = pd.date_range(pd.Timestamp(date, tz="UTC"), periods=24, freq="1h", tz="UTC")
        emit(cases, f"tromso/{klass}", klass, 69.6492, 18.9553, times)

    # Epoch sweep: random lat/lon/time over 2000-2050 to bound the error envelope.
    rng = random.Random(20240229)
    t0 = pd.Timestamp("2000-01-01", tz="UTC").value // 10**9
    t1 = pd.Timestamp("2050-12-31", tz="UTC").value // 10**9
    for i in range(200):
        lat = rng.uniform(-89.9, 89.9)
        lon = rng.uniform(-180.0, 180.0)
        t = pd.Timestamp(rng.randint(t0, t1), unit="s", tz="UTC")
        emit(cases, f"sweep/{i}", "sweep-2000-2050", lat, lon, pd.DatetimeIndex([t], tz="UTC"))

    doc = {
        "generator": "validation/pvlib/generate_reference.py",
        "reference_implementation": "pvlib-python (BSD-3-Clause) pvlib.solarposition.spa_python",
        "pvlib_version": pvlib.__version__,
        "pandas_version": pd.__version__,
        "algorithm": "NREL SPA, Reda & Andreas, NREL/TP-560-34302 (rev. Jan 2008)",
        "delta_t": "Espenak & Meeus polynomials (pvlib delta_t=None)",
        "observer_altitude_m": 0.0,
        "refraction": {"pressure_pa": PRESSURE_PA, "temperature_c": TEMP_C},
        "azimuth_convention": "degrees, 0 = North, increasing clockwise",
        "elevation_convention": "degrees above horizon, geometric (no refraction)",
        "case_count": len(cases),
        "cases": cases,
    }
    with open(OUT, "w") as f:
        json.dump(doc, f, indent=1)
        f.write("\n")
    print(f"wrote {OUT}: {len(cases)} cases")


if __name__ == "__main__":
    main()
