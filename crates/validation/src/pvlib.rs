//! Independent validation of `opensun-solar` against pvlib-python 0.15.2's SPA (629 cases)
//! plus version-pin and `spa_tables` structural integrity checks.

use opensun_solar::spa_tables::{
    B0, B1, L0, L1, L2, L3, L4, L5, NUTATION_ABCD, NUTATION_YTERMS, R0, R1, R2, R3, R4,
};
use opensun_solar::{
    ApparentAltitudeOptions, SunPositionInput, apparent_altitude, delta_t, get_sun_position,
};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;

const REFERENCE_JSON: &str = include_str!("../../../validation/pvlib/reference.json");
const REQUIREMENTS_TXT: &str = include_str!("../../../validation/pvlib/requirements.txt");
const DUMP_TABLES_PY: &str = include_str!("../../../validation/pvlib/dump_tables.py");

/// Max absolute error in geometric elevation, degrees. MUST NOT be weakened.
const TOL_ELEVATION_DEG: f64 = 0.0005;
/// Max absolute error in azimuth, degrees, for cases with elevation <= 85°. MUST NOT be weakened.
const TOL_AZIMUTH_DEG: f64 = 0.0005;
/// Max great-circle separation on the sky sphere, degrees (all cases). MUST NOT be weakened.
const TOL_SEPARATION_DEG: f64 = 0.0005;
/// Max absolute error in refraction-corrected apparent elevation, degrees. MUST NOT be weakened.
const TOL_APPARENT_DEG: f64 = 0.0005;
/// Azimuth is ill-conditioned near zenith; raw azimuth check excludes > 85°, while great-circle separation covers all cases.
const ZENITH_GUARD_DEG: f64 = 85.0;

const DEG: f64 = PI / 180.0;
const RAD: f64 = 180.0 / PI;

#[derive(Debug, Deserialize)]
struct ReferenceCase {
    name: String,
    class: String,
    #[allow(dead_code)]
    site: String,
    #[allow(dead_code)]
    utc: String,
    latitude_deg: f64,
    longitude_deg: f64,
    timestamp_ms: f64,
    azimuth_deg: f64,
    elevation_deg: f64,
    apparent_elevation_deg: f64,
}

#[derive(Debug, Deserialize)]
struct ReferenceDataset {
    pvlib_version: String,
    pandas_version: String,
    case_count: usize,
    #[allow(dead_code)]
    reference_implementation: String,
    cases: Vec<ReferenceCase>,
}

#[derive(Debug, Default, Clone, Copy)]
struct ErrorStats {
    elevation: f64,
    azimuth: f64,
    separation: f64,
    apparent: f64,
    n: usize,
}

impl ErrorStats {
    fn record(&mut self, d_el: f64, d_az: f64, d_sep: f64, d_app: f64) {
        self.elevation = self.elevation.max(d_el);
        self.azimuth = self.azimuth.max(d_az);
        self.separation = self.separation.max(d_sep);
        self.apparent = self.apparent.max(d_app);
        self.n += 1;
    }
}

fn angle_diff_deg(a: f64, b: f64) -> f64 {
    let mut d = (a - b) % 360.0;
    if d > 180.0 {
        d -= 360.0;
    }
    if d < -180.0 {
        d += 360.0;
    }
    d.abs()
}

fn separation_deg(az1: f64, el1: f64, az2: f64, el2: f64) -> f64 {
    let c = (el1 * DEG).sin() * (el2 * DEG).sin()
        + (el1 * DEG).cos() * (el2 * DEG).cos() * ((az1 - az2) * DEG).cos();
    c.clamp(-1.0, 1.0).acos() * RAD
}

fn evaluate_all_cases(dataset: &ReferenceDataset) -> (BTreeMap<String, ErrorStats>, ErrorStats) {
    let mut by_class: BTreeMap<String, ErrorStats> = BTreeMap::new();
    let mut overall = ErrorStats::default();

    for c in &dataset.cases {
        let p = get_sun_position(SunPositionInput {
            latitude: c.latitude_deg,
            longitude: c.longitude_deg,
            timestamp: c.timestamp_ms,
        });
        let el = p.altitude * RAD;
        let az = p.azimuth * RAD;
        let d_el = (el - c.elevation_deg).abs();
        let d_az = if c.elevation_deg > ZENITH_GUARD_DEG {
            0.0
        } else {
            angle_diff_deg(az, c.azimuth_deg)
        };
        let d_sep = separation_deg(az, el, c.azimuth_deg, c.elevation_deg);
        let d_app = (apparent_altitude(p.altitude, ApparentAltitudeOptions::default()) * RAD
            - c.apparent_elevation_deg)
            .abs();

        assert!(
            d_el < TOL_ELEVATION_DEG,
            "case {} elevation error {} >= {}",
            c.name,
            d_el,
            TOL_ELEVATION_DEG
        );
        assert!(
            d_az < TOL_AZIMUTH_DEG,
            "case {} azimuth error {} >= {}",
            c.name,
            d_az,
            TOL_AZIMUTH_DEG
        );
        assert!(
            d_sep < TOL_SEPARATION_DEG,
            "case {} separation {} >= {}",
            c.name,
            d_sep,
            TOL_SEPARATION_DEG
        );
        assert!(
            d_app < TOL_APPARENT_DEG,
            "case {} apparent elevation error {} >= {}",
            c.name,
            d_app,
            TOL_APPARENT_DEG
        );

        by_class
            .entry(c.class.clone())
            .or_default()
            .record(d_el, d_az, d_sep, d_app);
        overall.record(d_el, d_az, d_sep, d_app);
    }

    (by_class, overall)
}

#[test]
fn pvlib_629_cases_all_classes_events_seasons_and_tolerances() {
    let dataset: ReferenceDataset =
        serde_json::from_str(REFERENCE_JSON).expect("valid pvlib reference.json");
    assert_eq!(dataset.case_count, 629);
    assert_eq!(dataset.cases.len(), 629);

    let (by_class, overall) = evaluate_all_cases(&dataset);
    assert_eq!(overall.n, 629);

    let required_classes = [
        "equator",
        "mid-latitude",
        "high-latitude",
        "southern-hemisphere",
        "polar-day",
        "polar-night",
        "sweep-2000-2050",
    ];
    for klass in required_classes {
        let stats = by_class
            .get(klass)
            .unwrap_or_else(|| panic!("missing required pvlib case class {klass}"));
        assert!(stats.n > 0, "class {klass} has 0 cases");
        assert!(stats.elevation < TOL_ELEVATION_DEG);
        assert!(stats.azimuth < TOL_AZIMUTH_DEG);
        assert!(stats.separation < TOL_SEPARATION_DEG);
        assert!(stats.apparent < TOL_APPARENT_DEG);
    }
    assert_eq!(by_class.len(), required_classes.len());

    for event in ["sunrise", "solar-noon", "sunset"] {
        let suffix = format!("/{event}");
        assert!(
            dataset.cases.iter().any(|c| c.name.ends_with(&suffix)),
            "missing event {event}"
        );
    }

    for season in [
        "leap-day",
        "spring-equinox",
        "summer-solstice",
        "autumn-equinox",
        "winter-solstice",
    ] {
        let needle = format!("/{season}/");
        assert!(
            dataset.cases.iter().any(|c| c.name.contains(&needle)),
            "missing season/date {season}"
        );
    }

    assert!(overall.elevation < TOL_ELEVATION_DEG);
    assert!(overall.azimuth < TOL_AZIMUTH_DEG);
    assert!(overall.separation < TOL_SEPARATION_DEG);
    assert!(overall.apparent < TOL_APPARENT_DEG);
}

#[test]
fn delta_t_is_finite_positive_and_strictly_increasing_2000_to_2050() {
    let mut prev = delta_t(2000, 1);
    assert!(prev.is_finite());
    assert!(prev > 60.0);
    for year in 2001..=2050 {
        let cur = delta_t(year, 1);
        assert!(cur.is_finite(), "delta_t({year}, 1) must be finite");
        assert!(
            cur > prev,
            "delta_t({year}, 1) = {cur} must exceed delta_t({}, 1) = {prev}",
            year - 1
        );
        prev = cur;
    }
}

fn parse_requirements_pins(text: &str) -> BTreeMap<String, String> {
    let mut pins = BTreeMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((pkg, ver)) = trimmed.split_once("==") {
            let pkg = pkg.trim();
            let ver = ver.trim();
            if !pkg.is_empty() && !ver.is_empty() && !ver.contains(char::is_whitespace) {
                pins.insert(pkg.to_string(), ver.to_string());
            }
        }
    }
    pins
}

fn parse_generated_table_names(py_source: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for line in py_source.lines() {
        for marker in ["pub const ", "export const "] {
            if let Some(after) = line.split(marker).nth(1) {
                let ident: String = after
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !ident.is_empty() {
                    names.insert(ident);
                }
            }
        }
        if let Some(after_for) = line.split("for name in [").nth(1)
            && let Some(list_body) = after_for.split(']').next()
        {
            for item in list_body.split(',') {
                let cleaned = item.trim().trim_matches('"').trim_matches('\'');
                if !cleaned.is_empty() {
                    names.insert(cleaned.to_string());
                }
            }
        }
    }
    names
}

#[test]
fn pvlib_version_pins_and_spa_tables_integrity() {
    let pins = parse_requirements_pins(REQUIREMENTS_TXT);
    assert_eq!(pins.get("pvlib").map(String::as_str), Some("0.15.2"));
    assert_eq!(pins.get("pandas").map(String::as_str), Some("3.0.5"));

    let dataset: ReferenceDataset =
        serde_json::from_str(REFERENCE_JSON).expect("valid pvlib reference.json");
    assert_eq!(&dataset.pvlib_version, &pins["pvlib"]);
    assert_eq!(&dataset.pandas_version, &pins["pandas"]);

    let generator_names = parse_generated_table_names(DUMP_TABLES_PY);
    assert_eq!(generator_names.len(), 15);

    let exported_names: BTreeSet<String> = [
        "L0",
        "L1",
        "L2",
        "L3",
        "L4",
        "L5",
        "B0",
        "B1",
        "R0",
        "R1",
        "R2",
        "R3",
        "R4",
        "NUTATION_YTERMS",
        "NUTATION_ABCD",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    assert_eq!(exported_names, generator_names);

    // Dominant Earth mean-longitude term from Reda & Andreas NREL/TP-560-34302 Table A4.2.
    assert_eq!(L0[0], [175_347_046.0, 0.0, 0.0]);

    let periodic_tables: &[(&str, &[[f64; 3]], usize)] = &[
        ("L0", L0, 64),
        ("L1", L1, 34),
        ("L2", L2, 20),
        ("L3", L3, 7),
        ("L4", L4, 3),
        ("L5", L5, 1),
        ("B0", B0, 5),
        ("B1", B1, 2),
        ("R0", R0, 40),
        ("R1", R1, 10),
        ("R2", R2, 6),
        ("R3", R3, 2),
        ("R4", R4, 1),
    ];
    for &(name, rows, expected_len) in periodic_tables {
        assert_eq!(rows.len(), expected_len, "{name} row count");
        for row in rows {
            assert_eq!(row.len(), 3, "{name} arity");
            for v in row {
                assert!(v.is_finite(), "{name} contains non-finite coefficient");
            }
        }
    }

    assert_eq!(NUTATION_YTERMS.len(), 63);
    for row in NUTATION_YTERMS {
        assert_eq!(row.len(), 5);
    }

    assert_eq!(NUTATION_ABCD.len(), 63);
    for row in NUTATION_ABCD {
        assert_eq!(row.len(), 4);
        for v in row {
            assert!(v.is_finite(), "NUTATION_ABCD contains non-finite coefficient");
        }
    }
}
