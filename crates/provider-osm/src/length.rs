//! OSM length-tag parsing. Metres unless a unit says otherwise (OSM wiki: units).
//! Ambiguous or malformed strings are rejected rather than guessed.

pub const FEET_TO_M: f64 = 0.3048;

/// Consume a plain unsigned decimal matching `\d+(?:\.\d+)?` from the start of `s`.
fn consume_decimal(s: &str) -> Option<(f64, &str)> {
    let bytes = s.as_bytes();
    let int_len = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    if int_len == 0 {
        return None;
    }

    let total_len = if bytes.get(int_len) == Some(&b'.') {
        let frac_len = bytes[int_len + 1..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if frac_len > 0 {
            int_len + 1 + frac_len
        } else {
            int_len
        }
    } else {
        int_len
    };

    let val = s[..total_len]
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())?;
    Some((val, &s[total_len..]))
}

fn strip_ascii_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len()
        && s.is_char_boundary(prefix.len())
        && s[..prefix.len()].eq_ignore_ascii_case(prefix)
    {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

fn is_metre_unit(unit: &str) -> bool {
    unit.is_empty()
        || unit.eq_ignore_ascii_case("m")
        || unit.eq_ignore_ascii_case("metre")
        || unit.eq_ignore_ascii_case("metres")
        || unit.eq_ignore_ascii_case("meter")
        || unit.eq_ignore_ascii_case("meters")
}

fn is_inch_unit(unit: &str) -> bool {
    unit.eq_ignore_ascii_case("in")
        || unit.eq_ignore_ascii_case("inches")
        || unit == "\""
        || unit == "''"
}

/// Parse an OSM length tag to metres.
///
/// Accepts plain decimal metres (`12`, `12.5`, `12 m`, `12 meter(s)`, `12 metre(s)`)
/// and imperial feet/inches (`12 ft`, `12 feet`, `12'`, `12'6"`, `12' 6''`,
/// `12 ft 6 in`, `12 feet 6 inches`). Rejects commas (`1,234`), hex, scientific
/// notation, ranges (`12-15`), negatives, and blank inputs.
pub fn parse_length_metres(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }

    let (first_num, rest) = consume_decimal(s)?;
    let rest = rest.trim_start();

    if is_metre_unit(rest) {
        return first_num.is_finite().then_some(first_num);
    }

    let after_ft = strip_ascii_prefix_ci(rest, "feet")
        .or_else(|| strip_ascii_prefix_ci(rest, "ft"))
        .or_else(|| rest.strip_prefix('\''))?;

    let inches = if after_ft.is_empty() {
        0.0
    } else {
        let after_ft = after_ft.trim_start();
        let (in_num, after_in_num) = consume_decimal(after_ft)?;
        let unit_in = after_in_num.trim_start();
        if !is_inch_unit(unit_in) {
            return None;
        }
        in_num
    };

    let metres = (first_num + inches / 12.0) * FEET_TO_M;
    metres.is_finite().then_some(metres)
}
