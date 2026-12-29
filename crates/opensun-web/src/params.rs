//! URL parameter trust boundary, pure-Rust ISO-8601 UTC parsing/formatting,
//! shareable permalink builder, and surface orientation presets.

use opensun_solar::days_in_month;
pub use opensun_solar::{SurfaceOrientation, civil_from_days, days_from_civil};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const DEFAULT_LAT: f64 = 48.1372;
pub const DEFAULT_LON: f64 = 11.5756;
pub const DEFAULT_ZOOM: f64 = 4.0;
/// Deterministic fallback instant (`2026-06-21T12:00:00.000Z`) for headless callers of [`parse_params`].
pub const DEFAULT_FALLBACK_EPOCH_MS: f64 = 1_782_043_200_000.0;

pub const VERIFY_SCENE_IDS: [&str; 6] = [
    "solar",
    "buildings",
    "terrain",
    "shadows",
    "exposure",
    "quality",
];

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Center {
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    pub timestamp_utc: String,
    pub center: Center,
    pub zoom: f64,
    pub scene: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedParams {
    pub state: AppState,
    pub timestamp_ms: f64,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsoParseError {
    InvalidInstant,
    MissingOffset,
}

fn parse_ascii_u32(s: &str) -> Option<u32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u32>().ok()
}

/// Parse an ISO-8601 date-time string, distinguishing syntax failures from missing UTC offsets.
pub fn parse_iso8601_instant(raw: &str) -> Result<f64, IsoParseError> {
    if raw.is_empty() {
        return Err(IsoParseError::InvalidInstant);
    }
    // Parse YYYY-MM-DD (or signed 6-digit expanded year ±YYYYYY-MM-DD).
    let (year, rest) = if let Some(stripped) = raw.strip_prefix('+') {
        if stripped.len() < 7 || stripped.as_bytes().get(6) != Some(&b'-') {
            return Err(IsoParseError::InvalidInstant);
        }
        let y = parse_ascii_u32(&stripped[..6]).ok_or(IsoParseError::InvalidInstant)? as i32;
        (y, &stripped[7..])
    } else if let Some(stripped) = raw.strip_prefix('-') {
        if stripped.len() < 7 || stripped.as_bytes().get(6) != Some(&b'-') {
            return Err(IsoParseError::InvalidInstant);
        }
        let y = parse_ascii_u32(&stripped[..6]).ok_or(IsoParseError::InvalidInstant)? as i32;
        (-y, &stripped[7..])
    } else {
        if raw.len() < 5 || raw.as_bytes().get(4) != Some(&b'-') {
            return Err(IsoParseError::InvalidInstant);
        }
        let y = parse_ascii_u32(&raw[..4]).ok_or(IsoParseError::InvalidInstant)? as i32;
        (y, &raw[5..])
    };

    if rest.len() < 5 || rest.as_bytes().get(2) != Some(&b'-') {
        return Err(IsoParseError::InvalidInstant);
    }
    let month = parse_ascii_u32(&rest[..2]).ok_or(IsoParseError::InvalidInstant)? as u8;
    let day = parse_ascii_u32(&rest[3..5]).ok_or(IsoParseError::InvalidInstant)? as u8;
    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return Err(IsoParseError::InvalidInstant);
    }

    let after_date = &rest[5..];
    if after_date.is_empty() {
        return Err(IsoParseError::MissingOffset);
    }

    let first_sep = after_date.as_bytes()[0];
    if first_sep != b'T' && first_sep != b't' && first_sep != b' ' {
        return Err(IsoParseError::InvalidInstant);
    }
    let time_part = &after_date[1..];
    if time_part.len() < 5 || time_part.as_bytes().get(2) != Some(&b':') {
        return Err(IsoParseError::InvalidInstant);
    }
    let hour = parse_ascii_u32(&time_part[..2]).ok_or(IsoParseError::InvalidInstant)?;
    let minute = parse_ascii_u32(&time_part[3..5]).ok_or(IsoParseError::InvalidInstant)?;
    if hour > 23 || minute > 59 {
        return Err(IsoParseError::InvalidInstant);
    }
    let mut cursor = &time_part[5..];

    let mut second: u32 = 0;
    let mut millis: f64 = 0.0;
    if let Some(after_colon) = cursor.strip_prefix(':') {
        if after_colon.len() < 2 {
            return Err(IsoParseError::InvalidInstant);
        }
        second = parse_ascii_u32(&after_colon[..2]).ok_or(IsoParseError::InvalidInstant)?;
        if second > 59 {
            return Err(IsoParseError::InvalidInstant);
        }
        cursor = &after_colon[2..];
        if let Some(after_dot) = cursor.strip_prefix('.') {
            let frac_len = after_dot.bytes().take_while(|b| b.is_ascii_digit()).count();
            if frac_len == 0 {
                return Err(IsoParseError::InvalidInstant);
            }
            let frac_str = &after_dot[..frac_len];
            let frac_val: f64 = frac_str
                .parse()
                .map_err(|_| IsoParseError::InvalidInstant)?;
            millis = frac_val * 10.0_f64.powi(3 - (frac_len as i32));
            cursor = &after_dot[frac_len..];
        }
    }

    if cursor.is_empty() {
        return Err(IsoParseError::MissingOffset);
    }

    let offset_ms: i64 = if cursor == "Z" {
        0
    } else if cursor.starts_with('+') || cursor.starts_with('-') {
        let sign: i64 = if cursor.as_bytes()[0] == b'+' { 1 } else { -1 };
        let off = &cursor[1..];
        let (oh, om) = if off.len() == 5 && off.as_bytes().get(2) == Some(&b':') {
            (
                parse_ascii_u32(&off[..2]).ok_or(IsoParseError::InvalidInstant)?,
                parse_ascii_u32(&off[3..5]).ok_or(IsoParseError::InvalidInstant)?,
            )
        } else if off.len() == 4 {
            (
                parse_ascii_u32(&off[..2]).ok_or(IsoParseError::InvalidInstant)?,
                parse_ascii_u32(&off[2..4]).ok_or(IsoParseError::InvalidInstant)?,
            )
        } else {
            return Err(IsoParseError::InvalidInstant);
        };
        if oh > 23 || om > 59 {
            return Err(IsoParseError::InvalidInstant);
        }
        sign * (i64::from(oh) * 3_600_000 + i64::from(om) * 60_000)
    } else {
        return Err(IsoParseError::InvalidInstant);
    };

    let days = days_from_civil(year, month, day);
    let day_ms =
        i64::from(hour) * 3_600_000 + i64::from(minute) * 60_000 + i64::from(second) * 1_000;
    let total_ms = (days * 86_400_000 + day_ms - offset_ms) as f64 + millis.round();
    Ok(total_ms)
}

/// Parse `<input type="datetime-local">` value (`YYYY-MM-DDTHH:MM` or `YYYY-MM-DDTHH:MM:SS`) as UTC.
pub fn parse_datetime_local_utc(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let with_z = if trimmed.len() == 16 {
        format!("{trimmed}:00Z")
    } else if trimmed.ends_with('Z') {
        trimmed.to_string()
    } else {
        format!("{trimmed}Z")
    };
    parse_iso8601_instant(&with_z).ok()
}

fn decompose_utc_ms(ms: f64) -> (i32, u8, u8, u32, u32, u32, u32) {
    let rounded = if ms.is_finite() { ms.round() as i64 } else { 0 };
    let days = rounded.div_euclid(86_400_000);
    let rem = rounded.rem_euclid(86_400_000) as u64;
    let (year, month, day) = civil_from_days(days);
    let hour = (rem / 3_600_000) as u32;
    let minute = ((rem / 60_000) % 60) as u32;
    let second = ((rem / 1_000) % 60) as u32;
    let millis = (rem % 1_000) as u32;
    (year, month, day, hour, minute, second, millis)
}

/// Format UTC epoch milliseconds as `YYYY-MM-DDTHH:MM:SS.sssZ` (matching JS `Date.prototype.toISOString()`).
pub fn format_iso8601_utc(ms: f64) -> String {
    let (year, month, day, hour, minute, second, millis) = decompose_utc_ms(ms);
    if year >= 0 {
        format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
    } else {
        format!(
            "-{:06}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z",
            -year
        )
    }
}

/// Format UTC epoch milliseconds as `YYYY-MM-DD`.
pub fn fmt_date(ms: f64) -> String {
    let (year, month, day, _, _, _, _) = decompose_utc_ms(ms);
    if year >= 0 {
        format!("{year:04}-{month:02}-{day:02}")
    } else {
        format!("-{:06}-{month:02}-{day:02}", -year)
    }
}

/// Format UTC epoch milliseconds as `HH:MMZ`.
pub fn fmt_time(ms: f64) -> String {
    let (_, _, _, hour, minute, _, _) = decompose_utc_ms(ms);
    format!("{hour:02}:{minute:02}Z")
}

/// Format UTC epoch milliseconds for `<input type="datetime-local">` (`YYYY-MM-DDTHH:MM`).
pub fn fmt_datetime_local_utc(ms: f64) -> String {
    let (year, month, day, hour, minute, _, _) = decompose_utc_ms(ms);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}")
}

/// Time bound dated when it crosses UTC midnight relative to `window_start_ms`.
pub fn fmt_bound(ms: f64, window_start_ms: f64) -> String {
    let d = fmt_date(ms);
    if d == fmt_date(window_start_ms) {
        fmt_time(ms)
    } else {
        format!("{d} {}", fmt_time(ms))
    }
}

/// Clean human-facing decimal without trailing `.0` or floating-point subtraction noise.
pub fn fmt_clean_f64(v: f64) -> String {
    if !v.is_finite() {
        return v.to_string();
    }
    if (v - v.round()).abs() < 1e-9 && v.abs() < 1e15 {
        return format!("{}", v.round() as i64);
    }
    let s = format!("{v:.6}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Exact match to `/^[+-]?(\d+(\.\d*)?|\.\d+)$/`.
pub fn is_plain_decimal(raw: &str) -> bool {
    let s = raw
        .strip_prefix('+')
        .or_else(|| raw.strip_prefix('-'))
        .unwrap_or(raw);
    if s.is_empty() {
        return false;
    }
    let mut dots = 0usize;
    let mut digits = 0usize;
    for b in s.bytes() {
        if b.is_ascii_digit() {
            digits += 1;
        } else if b == b'.' {
            dots += 1;
            if dots > 1 {
                return false;
            }
        } else {
            return false;
        }
    }
    digits > 0
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn url_decode_component(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_query_map(search: &str) -> BTreeMap<String, Vec<String>> {
    let query = search.strip_prefix('?').unwrap_or(search);
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if query.is_empty() {
        return map;
    }
    for segment in query.split('&') {
        if segment.is_empty() {
            continue;
        }
        let (k_raw, v_raw) = match segment.split_once('=') {
            Some((k, v)) => (k, v),
            None => (segment, ""),
        };
        let key = url_decode_component(k_raw);
        let val = url_decode_component(v_raw);
        map.entry(key).or_default().push(val);
    }
    map
}

fn single_param(
    params: &BTreeMap<String, Vec<String>>,
    errors: &mut Vec<String>,
    key: &str,
) -> Option<String> {
    let vals = params.get(key)?;
    if vals.len() > 1 {
        errors.push(format!(
            "{key} given {} times ({}); it must appear at most once",
            vals.len(),
            vals.join(", ")
        ));
        return None;
    }
    vals.first().cloned()
}

fn bounded_param(
    params: &BTreeMap<String, Vec<String>>,
    errors: &mut Vec<String>,
    key: &str,
    min: i32,
    max: i32,
    default: f64,
) -> f64 {
    let Some(raw) = single_param(params, errors, key) else {
        return default;
    };
    if is_plain_decimal(&raw)
        && let Ok(val) = raw.parse::<f64>()
        && val.is_finite()
        && val >= f64::from(min)
        && val <= f64::from(max)
    {
        return val;
    }
    errors.push(format!(
        "{key}={raw} is not a decimal number in [{min}, {max}]; using {}",
        fmt_clean_f64(default)
    ));
    default
}

/// Pure deterministic URL trust-boundary parser using [`DEFAULT_FALLBACK_EPOCH_MS`] when `t` is omitted/invalid.
pub fn parse_params(search: &str) -> ParsedParams {
    parse_params_with_fallback(search, DEFAULT_FALLBACK_EPOCH_MS)
}

/// URL trust-boundary parser with caller-injected fallback UTC epoch milliseconds for missing/rejected `t`.
pub fn parse_params_with_fallback(search: &str, fallback_now_ms: f64) -> ParsedParams {
    let params = parse_query_map(search);
    let mut errors = Vec::new();

    let mut timestamp_ms = fallback_now_ms;
    if let Some(t_raw) = single_param(&params, &mut errors, "t") {
        match parse_iso8601_instant(&t_raw) {
            Ok(ms) => timestamp_ms = ms,
            Err(IsoParseError::InvalidInstant) => {
                errors.push(format!(
                    "t={t_raw} is not an ISO-8601 instant; using the current time"
                ));
            }
            Err(IsoParseError::MissingOffset) => {
                errors.push(format!(
                    "t={t_raw} has no UTC offset, so it is not a fixed instant; append Z or \u{00b1}HH:MM. Using the current time"
                ));
            }
        }
    }

    let lat = bounded_param(&params, &mut errors, "lat", -90, 90, DEFAULT_LAT);
    let lon = bounded_param(&params, &mut errors, "lon", -180, 180, DEFAULT_LON);
    let zoom = bounded_param(&params, &mut errors, "zoom", 0, 24, DEFAULT_ZOOM);

    let mut scene = None;
    if let Some(scene_raw) = single_param(&params, &mut errors, "scene") {
        if VERIFY_SCENE_IDS.contains(&scene_raw.as_str()) {
            scene = Some(scene_raw);
        } else {
            errors.push(format!(
                "scene={scene_raw} is not a known verify scene ({}); ignoring",
                VERIFY_SCENE_IDS.join(", ")
            ));
        }
    }

    ParsedParams {
        state: AppState {
            timestamp_utc: format_iso8601_utc(timestamp_ms),
            center: Center { lat, lon },
            zoom,
            scene,
        },
        timestamp_ms,
        errors,
    }
}

fn url_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Build a shareable query-relative permalink (`?t=...&lat=...&lon=...&zoom=...`) that works under
/// subpaths (e.g. GitHub Pages `/shadowcalculator/`) and round-trips through [`parse_params`].
pub fn build_permalink_href(state: &AppState) -> String {
    let mut parts = vec![
        format!("t={}", url_encode_component(&state.timestamp_utc)),
        format!("lat={}", fmt_clean_f64(state.center.lat)),
        format!("lon={}", fmt_clean_f64(state.center.lon)),
        format!("zoom={}", fmt_clean_f64(state.zoom)),
    ];
    if let Some(scene) = &state.scene {
        parts.push(format!("scene={}", url_encode_component(scene)));
    }
    format!("?{}", parts.join("&"))
}

/// Oriented-surface presets (`0°` = horizontal up, `90°` = vertical wall; azimuth `0°` = North, clockwise).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfacePreset {
    Horizontal,
    SouthFacade,
    EastFacade,
    WestFacade,
    NorthFacade,
    SouthRoof35,
    Custom,
}

impl SurfacePreset {
    pub const ALL: [Self; 7] = [
        Self::Horizontal,
        Self::SouthFacade,
        Self::EastFacade,
        Self::WestFacade,
        Self::NorthFacade,
        Self::SouthRoof35,
        Self::Custom,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Horizontal => "horizontal",
            Self::SouthFacade => "south-facade",
            Self::EastFacade => "east-facade",
            Self::WestFacade => "west-facade",
            Self::NorthFacade => "north-facade",
            Self::SouthRoof35 => "south-roof-35",
            Self::Custom => "custom",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Horizontal => "Horizontal (ground / flat roof)",
            Self::SouthFacade => "South facade (90\u{00b0} tilt, 180\u{00b0} az)",
            Self::EastFacade => "East facade (90\u{00b0} tilt, 90\u{00b0} az)",
            Self::WestFacade => "West facade (90\u{00b0} tilt, 270\u{00b0} az)",
            Self::NorthFacade => "North facade (90\u{00b0} tilt, 0\u{00b0} az)",
            Self::SouthRoof35 => "South roof 35\u{00b0} (35\u{00b0} tilt, 180\u{00b0} az)",
            Self::Custom => "Custom tilt & azimuth",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "horizontal" => Some(Self::Horizontal),
            "south-facade" => Some(Self::SouthFacade),
            "east-facade" => Some(Self::EastFacade),
            "west-facade" => Some(Self::WestFacade),
            "north-facade" => Some(Self::NorthFacade),
            "south-roof-35" => Some(Self::SouthRoof35),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }

    /// Preset `(tilt_deg, azimuth_deg)`, or `None` for `Custom`.
    pub fn angles_deg(self) -> Option<(f64, f64)> {
        match self {
            Self::Horizontal => Some((0.0, 180.0)),
            Self::SouthFacade => Some((90.0, 180.0)),
            Self::EastFacade => Some((90.0, 90.0)),
            Self::WestFacade => Some((90.0, 270.0)),
            Self::NorthFacade => Some((90.0, 0.0)),
            Self::SouthRoof35 => Some((35.0, 180.0)),
            Self::Custom => None,
        }
    }
}

/// Convert UI degree angles (`tilt_deg` in `[0, 90]`, `azimuth_deg` in `[0, 360]`) to [`SurfaceOrientation`].
/// Returns `None` for horizontal (`tilt_deg == 0.0`) so default ground analysis omits `surface`.
pub fn resolve_surface_orientation(tilt_deg: f64, azimuth_deg: f64) -> Option<SurfaceOrientation> {
    let clamped_tilt = tilt_deg.clamp(0.0, 90.0);
    if clamped_tilt <= 0.0 {
        return None;
    }
    let wrapped_az = azimuth_deg.rem_euclid(360.0);
    Some(SurfaceOrientation {
        tilt_rad: clamped_tilt.to_radians(),
        azimuth_rad: wrapped_az.to_radians(),
    })
}

/// Timezone display mode for human-facing HUD local-time readouts (internal engine remains UTC).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeDisplayZone {
    SolarByLongitude,
    FixedOffsetMinutes(i32),
}

impl TimeDisplayZone {
    pub const PRESETS: [(&'static str, &'static str); 9] = [
        ("solar", "Local solar time (by longitude)"),
        ("0", "UTC (+00:00)"),
        ("60", "CET / UTC+01:00"),
        ("120", "CEST / UTC+02:00"),
        ("-300", "EST / UTC-05:00"),
        ("-240", "EDT / UTC-04:00"),
        ("-480", "PST / UTC-08:00"),
        ("540", "JST / UTC+09:00"),
        ("600", "AEST / UTC+10:00"),
    ];

    pub fn parse(raw: &str) -> Self {
        if raw == "solar" {
            Self::SolarByLongitude
        } else if let Ok(mins) = raw.parse::<i32>() {
            Self::FixedOffsetMinutes(mins.clamp(-840, 840))
        } else {
            Self::SolarByLongitude
        }
    }

    pub fn effective_offset_minutes(self, lon: f64) -> i32 {
        match self {
            Self::SolarByLongitude => ((lon.clamp(-180.0, 180.0) / 15.0) * 60.0).round() as i32,
            Self::FixedOffsetMinutes(m) => m,
        }
    }
}

/// Format UTC epoch milliseconds at `offset_minutes` as `HH:MM`.
pub fn format_offset_hhmm(timestamp_ms: f64, offset_minutes: i32) -> String {
    let shifted = timestamp_ms + f64::from(offset_minutes) * 60_000.0;
    let (_, _, _, hour, minute, _, _) = decompose_utc_ms(shifted);
    format!("{hour:02}:{minute:02}")
}

/// Format human-readable local solar or civil time readout alongside its explicit `UTC±HH:MM` offset.
pub fn format_local_time_readout(timestamp_ms: f64, lon: f64, zone: TimeDisplayZone) -> String {
    let mins = zone.effective_offset_minutes(lon);
    let shifted = timestamp_ms + f64::from(mins) * 60_000.0;
    let (year, month, day, hour, minute, _, _) = decompose_utc_ms(shifted);
    let sign = if mins >= 0 { '+' } else { '-' };
    let abs = mins.unsigned_abs();
    let oh = abs / 60;
    let om = abs % 60;
    let prefix = match zone {
        TimeDisplayZone::SolarByLongitude => "Local solar",
        TimeDisplayZone::FixedOffsetMinutes(_) => "Local civil",
    };
    format!(
        "{prefix}: {year:04}-{month:02}-{day:02} {hour:02}:{minute:02} (UTC{sign}{oh:02}:{om:02})"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{FRAC_PI_2, PI};

    #[test]
    fn rejects_malformed_url_parameters_matching_e2e_contract() {
        let cases = [
            ("lat=&lon=", "lat= is not a decimal"),
            ("lat=0x30", "lat=0x30 is not a decimal"),
            ("lat=%2048.1", "is not a decimal"),
            ("lat=1e999", "lat=1e999 is not a decimal"),
            ("lat=NaN", "lat=NaN is not a decimal"),
            ("lat=999", "not a decimal number in [-90, 90]"),
            (
                "lat=48&lat=999",
                "lat given 2 times (48, 999); it must appear at most once",
            ),
            (
                "lat=999&lat=48",
                "lat given 2 times (999, 48); it must appear at most once",
            ),
            ("t=2026-06-21T10:00:00", "has no UTC offset"),
            ("t=not-a-date", "is not an ISO-8601 instant"),
            ("scene=bogus", "scene=bogus is not a known verify scene"),
            (
                "zoom=99",
                "zoom=99 is not a decimal number in [0, 24]; using 4",
            ),
        ];

        for (query, expected) in cases {
            let parsed = parse_params(query);
            let joined = parsed.errors.join("\n");
            assert!(
                joined.contains(expected),
                "query `{query}` errors `{joined}` did not contain `{expected}`"
            );
            assert_eq!(
                parsed.state.center,
                Center {
                    lat: DEFAULT_LAT,
                    lon: DEFAULT_LON
                },
                "rejected input in `{query}` must fall back to Munich default"
            );
        }
    }

    #[test]
    fn accepts_utc_and_offset_instants_and_round_trips_permalink() {
        for raw_q in [
            "?t=2026-06-21T10:00:00Z",
            "?t=2026-06-21T12%3A00%3A00%2B02%3A00",
            "?t=2026-06-21T08:00:00-02:00",
        ] {
            let p = parse_params(raw_q);
            assert!(
                p.errors.is_empty(),
                "unexpected errors for {raw_q}: {:?}",
                p.errors
            );
            assert_eq!(p.state.timestamp_utc, "2026-06-21T10:00:00.000Z");
        }

        let p = parse_params("?t=2026-06-21T10:00:00Z&lat=52.52&lon=13.405&zoom=17&scene=quality");
        assert!(p.errors.is_empty());
        assert_eq!(
            p.state.center,
            Center {
                lat: 52.52,
                lon: 13.405
            }
        );
        assert_eq!(p.state.zoom, 17.0);
        assert_eq!(p.state.scene.as_deref(), Some("quality"));

        let href = build_permalink_href(&p.state);
        assert_eq!(
            href,
            "?t=2026-06-21T10%3A00%3A00.000Z&lat=52.52&lon=13.405&zoom=17&scene=quality"
        );
        let round_trip = parse_params(&href);
        assert!(round_trip.errors.is_empty());
        assert_eq!(round_trip.state, p.state);
    }

    #[test]
    fn datetime_local_and_bound_formatters_handle_utc_midnight_crossing() {
        let ms = parse_datetime_local_utc("2026-12-21T15:30").unwrap();
        assert_eq!(format_iso8601_utc(ms), "2026-12-21T15:30:00.000Z");
        assert_eq!(fmt_datetime_local_utc(ms), "2026-12-21T15:30");

        let start = parse_iso8601_instant("2026-06-20T23:00:00Z").unwrap();
        let same_day = parse_iso8601_instant("2026-06-20T23:45:00Z").unwrap();
        let next_day = parse_iso8601_instant("2026-06-21T04:15:00Z").unwrap();
        assert_eq!(fmt_bound(same_day, start), "23:45Z");
        assert_eq!(fmt_bound(next_day, start), "2026-06-21 04:15Z");
    }

    #[test]
    fn surface_presets_map_to_expected_radians() {
        assert_eq!(resolve_surface_orientation(0.0, 180.0), None);
        let south = SurfacePreset::SouthFacade.angles_deg().unwrap();
        let orient = resolve_surface_orientation(south.0, south.1).unwrap();
        assert!((orient.tilt_rad - FRAC_PI_2).abs() < 1e-12);
        assert!((orient.azimuth_rad - PI).abs() < 1e-12);
    }
}
