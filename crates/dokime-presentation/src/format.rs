// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Locale-independent reader labels with explicit offsets for wall-clock times.

use dokime_protocol::{
    host::{ValueFormat, value_format_kind::Kind as Format},
    model::{Parameter, Value, ValueType, parameter_expansion::Kind as Expansion, value::Kind},
};
use num_bigint::BigUint;
use prost_types::Timestamp;
use time::OffsetDateTime;

pub fn title(s: &str) -> String {
    let words: Vec<_> = s.split(['_', '-', ' ']).filter(|w| !w.is_empty()).collect();
    words
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let lower = w.to_lowercase();
            if matches!(lower.as_str(), "rms" | "ac" | "dc") {
                return lower.to_uppercase();
            }
            if i > 0
                && i + 1 < words.len()
                && "a an the and or but nor of in on at to for by with from as into per via vs over up off"
                    .split_whitespace()
                    .any(|s| s == lower)
                && !(matches!(lower.as_str(), "up" | "off" | "on" | "in" | "over")
                    && "back turn log sign set power switch clean shut hand take"
                        .split_whitespace()
                        .any(|s| words[i - 1].eq_ignore_ascii_case(s)))
            {
                return lower;
            }
            let mut chars = w.chars();
            format!("{}{}", chars.next().unwrap().to_uppercase(), chars.as_str())
        })
        .collect::<Vec<_>>()
        .join(" ")
}
/// Stream fields may carry their unit only in the identifier.
pub fn field(key: &str, unit: &str) -> (String, String) {
    let Some((name, suffix)) = key.rsplit_once('_') else { return (title(key), unit.to_owned()) };
    let symbol = if unit.is_empty() {
        ["V", "mV", "kV", "A", "mA", "µA", "W", "mW", "kW", "Wh", "kWh", "Hz", "kHz", "MHz", "K", "s", "ms", "ns", "J", "VA", "Ah", "rpm"]
            .into_iter()
            .find(|s| suffix.eq_ignore_ascii_case(s))
            .unwrap_or_default()
    } else {
        unit
    };
    let key = if suffix.eq_ignore_ascii_case(symbol) { name } else { key };
    (title(key), symbol.to_owned())
}

pub fn unit(label: &str, symbol: &str) -> String {
    match self::symbol(symbol).as_str() {
        "" => label.into(),
        u => format!("{label} [{u}]"),
    }
}
/// A unit as its symbol: common ASCII spellings become Ω, µ and °, in one place for every view.
pub fn symbol(unit: &str) -> String {
    let unit = unit.trim();
    let named = match unit.to_ascii_lowercase().as_str() {
        "ohm" | "ohms" => Some("Ω"),
        "kohm" | "kohms" => Some("kΩ"),
        "mohm" | "mohms" if unit.starts_with('M') => Some("MΩ"),
        "mohm" | "mohms" => Some("mΩ"),
        "degc" | "deg c" | "deg_c" | "celsius" => Some("°C"),
        "degf" | "deg f" | "deg_f" | "fahrenheit" => Some("°F"),
        "deg" | "degree" | "degrees" => Some("°"),
        "percent" | "pct" => Some("%"),
        _ => None,
    };
    if let Some(named) = named {
        return named.into();
    }
    // A leading u before a unit letter is the micro prefix: us, uA, uV, uF, uH, um, ug.
    match unit.strip_prefix('u') {
        Some(rest) if matches!(rest, "s" | "A" | "V" | "F" | "H" | "m" | "g" | "W" | "J" | "C" | "Hz" | "Ω") => format!("µ{rest}"),
        _ => unit.into(),
    }
}
pub fn decimal(n: f64, digits: usize) -> String {
    let s = format!("{n:.prec$}", prec = digits.min(100));
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').into() } else { s }
}
pub fn duration(seconds: f64) -> Option<String> {
    if !seconds.is_finite() {
        return None;
    }
    let s = seconds.abs();
    let sign = if seconds < 0. { "-" } else { "" };
    if s == 0. {
        return Some("0 s".into());
    }
    for (scale, limit, u) in [(1e-6, 0.001, "µs"), (0.001, 1., "ms"), (1., 59.5, "s")] {
        if s < limit {
            let v = format!("{:.2e}", s / scale).parse::<f64>().ok()?;
            if v * scale < limit {
                return Some(format!("{sign}{v} {u}"));
            }
        }
    }
    let s = s.round() as u64;
    let (a, b, u, v) = if s < 3600 { (s / 60, s % 60, "min", "s") } else { (s / 3600, s / 60 % 60, "h", "min") };
    Some(if b == 0 { format!("{sign}{a} {u}") } else { format!("{sign}{a} {u} {b} {v}") })
}
fn scientific(n: f64, d: usize) -> String {
    let s = format!("{n:.d$e}");
    let (m, e) = s.split_once('e').unwrap();
    format!("{m}e{}{e}", if e.starts_with('-') { "" } else { "+" })
}
fn format_kind(f: Option<&ValueFormat>) -> Option<&Format> {
    f?.kind.as_ref()?.kind.as_ref()
}
pub fn number(n: f64, f: Option<&ValueFormat>, increment: Option<f64>) -> String {
    if !n.is_finite() {
        return String::new();
    }
    let step = increment.filter(|v| v.is_finite() && *v > 0.).map(f64::log10);
    let log = n.abs().log10();
    match format_kind(f) {
        Some(Format::Fixed(v)) => format!("{n:.d$}", d = v.decimals.min(100) as usize),
        Some(Format::Normal(v)) if v.max_fraction_digits.is_some() => decimal(n, v.max_fraction_digits.unwrap() as usize),
        Some(Format::Scientific(v)) => scientific(n, v.significant_digits.clamp(1, 101) as usize - 1),
        _ if n == 0. => "0".into(),
        Some(Format::Engineering(_) | Format::SiPrefix(_)) => {
            let e = (log / 3.).floor() as i32 * 3;
            let (e, d, suffix) = match format_kind(f) {
                Some(Format::Engineering(v)) => (e, v.significant_digits, format!("e{e:+}")),
                Some(Format::SiPrefix(v)) => {
                    let e = e.clamp(-24, 18);
                    (
                        e,
                        v.significant_digits,
                        ["y", "z", "a", "f", "p", "n", "µ", "m", "", "k", "M", "G", "T", "P", "E"][(e / 3 + 8) as usize].into(),
                    )
                }
                _ => unreachable!(),
            };
            let m = n / 10f64.powi(e);
            format!("{m:.prec$}{suffix}", prec = (d as f64 - 1. - m.abs().log10().floor()).clamp(0., 100.) as usize)
        }
        _ if !(1e-3..1e6).contains(&n.abs()) => scientific(n, step.map_or(1, |s| (log.floor() - s.floor()).clamp(0., 6.) as usize)),
        _ => decimal(n, step.map_or(4, |s| (-s).ceil().clamp(0., 6.) as usize)),
    }
}
pub fn seconds(t: &Timestamp) -> f64 {
    t.seconds as f64 + f64::from(t.nanos) * 1e-9
}
pub fn timestamp(
    t: &Timestamp, f: Option<&ValueFormat>, run: Option<&Timestamp>, cycle: Option<&Timestamp>, offset: time::UtcOffset,
) -> String {
    let pattern = match format_kind(f) {
        Some(Format::ElapsedSinceRun(v) | Format::ElapsedSinceCycle(v)) => {
            let start = if matches!(format_kind(f), Some(Format::ElapsedSinceRun(_))) { run } else { cycle };
            let s = start.map_or(0., |a| seconds(t) - seconds(a));
            return match v.unit {
                2 => format!("{}ms", (s * 1000.).round()),
                3 => format!("{:.1}m", s / 60.),
                _ => format!("{s:.1}s"),
            };
        }
        Some(Format::AbsoluteTime(v)) => &v.pattern,
        _ => "%Y-%m-%d %H:%M:%S",
    };
    let Ok(d) = OffsetDateTime::from_unix_timestamp_nanos(i128::from(t.seconds) * 1_000_000_000 + i128::from(t.nanos)) else {
        return "-".into();
    };
    let mut out = String::new();
    let Some(d) = d.checked_to_offset(offset) else { return "-".into() };
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        out += &match chars.next() {
            Some('Y') => d.year().to_string(),
            Some('m') => format!("{:02}", d.month() as u8),
            Some('d') => format!("{:02}", d.day()),
            Some('H') => format!("{:02}", d.hour()),
            Some('M') => format!("{:02}", d.minute()),
            Some('S') => format!("{:02}", d.second()),
            Some('L') => format!("{:03}", d.millisecond()),
            Some('%') | None => "%".into(),
            Some(x) => format!("%{x}"),
        };
    }
    out
}
pub fn time_of_day(t: &Timestamp, offset: time::UtcOffset) -> String {
    let full = timestamp(t, None, None, None, offset);
    full.split_once(' ').map_or("-", |(_, s)| &s[..5]).into()
}
pub fn relative_time(t: &Timestamp, now: &Timestamp) -> String {
    let s = (seconds(now) - seconds(t)) as u64;
    match s {
        0..45 => "just now".into(),
        45..3600 => format!("{} min ago", s / 60),
        3600..86400 => format!("{} hr ago", s / 3600),
        _ => format!("{} d ago", s / 86400),
    }
}
fn exact(v: &dokime_protocol::model::ExactNumber) -> Option<String> {
    let mut n = v.numerator.parse::<BigUint>().ok()?;
    let mut d = v.denominator.parse::<BigUint>().ok()?;
    if d == BigUint::ZERO {
        return None;
    }
    let (mut a, mut b) = (n.clone(), d.clone());
    while b != BigUint::ZERO {
        (a, b) = (b.clone(), a % b)
    }
    n /= &a;
    d /= a;
    let sign = if v.negative && n != BigUint::ZERO { "-" } else { "" };
    let mut finite = d.clone();
    for p in [2u32, 5] {
        while &finite % p == BigUint::ZERO {
            finite /= p
        }
    }
    if finite != BigUint::from(1u32) {
        return Some(format!("{sign}{n}/{d}"));
    }
    let mut out = format!("{sign}{}", &n / &d);
    n %= &d;
    if n != BigUint::ZERO {
        out.push('.')
    }
    while n != BigUint::ZERO {
        n *= 10u32;
        out += &(&n / &d).to_string();
        n %= &d
    }
    Some(out)
}
pub fn numeric(v: &Value) -> Option<f64> {
    let x = match v.kind.as_ref()? {
        Kind::Number(x) => *x,
        Kind::Integer(x) => *x as f64,
        Kind::UnsignedInteger(x) => *x as f64,
        Kind::Exact(v) => v.numerator.parse::<f64>().ok()? / v.denominator.parse::<f64>().ok()? * if v.negative { -1. } else { 1. },
        _ => return None,
    };
    x.is_finite().then_some(x)
}
pub fn value(v: &Value, f: Option<&ValueFormat>) -> String {
    match v.kind.as_ref() {
        Some(Kind::Integer(x)) => x.to_string(),
        Some(Kind::UnsignedInteger(x)) => x.to_string(),
        Some(Kind::Exact(x)) => exact(x).unwrap_or_else(|| "-".into()),
        Some(Kind::Number(x)) => number(*x, f, None),
        Some(Kind::Datetime(t)) => timestamp(t, f, None, None, time::UtcOffset::UTC),
        Some(Kind::Boolean(b)) => b.to_string(),
        Some(Kind::Text(s)) => s.clone(),
        Some(Kind::Data(b)) => serde_json::to_string(b).unwrap(),
        Some(Kind::List(l)) => format!(
            "[{}]",
            l.values
                .iter()
                .map(|v| match &v.kind {
                    Some(Kind::Text(s)) => serde_json::to_string(s).unwrap(),
                    Some(Kind::Null(_)) => "null".into(),
                    _ => value(v, f),
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => "-".into(),
    }
}
pub fn is_path(s: &str, key: &str) -> bool {
    let s = s.trim();
    let sep = ['/', '\\'];
    (key.to_ascii_lowercase().split('_').any(|k| matches!(k, "dir" | "path" | "directory" | "file" | "folder")) && s.contains(sep))
        || (s.len() > 3 && s.as_bytes()[0].is_ascii_alphabetic() && (s[1..].starts_with(":/") || s[1..].starts_with(":\\")))
        || s.starts_with("\\\\") && s.split(sep).filter(|s| !s.is_empty()).count() >= 2
        || s.strip_prefix('/').is_some_and(|s| !s.starts_with('/') && s.contains('/'))
}
pub fn compact_path(s: &str) -> String {
    let sep = if s.contains('\\') { "\\" } else { "/" };
    let parts: Vec<_> = s.trim().split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    if parts.len() <= 3 { s.trim().into() } else { format!("...{sep}{}", parts[parts.len() - 2..].join(sep)) }
}
pub fn parameter_groups(parameters: &[Parameter]) -> Vec<(&str, Vec<&Parameter>)> {
    let mut groups: Vec<(&str, Vec<&Parameter>)> = vec![];
    for p in parameters {
        let label = ["group_label", "group", "group_id"]
            .into_iter()
            .find_map(|k| match p.metadata.as_ref()?.attributes.get(k)?.kind.as_ref()? {
                Kind::Text(s) if !s.trim().is_empty() => Some(s.trim()),
                _ => None,
            })
            .unwrap_or(if p.group.is_empty() { "Parameters" } else { &p.group });
        if let Some((_, rows)) = groups.iter_mut().find(|(l, _)| *l == label) { rows.push(p) } else { groups.push((label, vec![p])) }
    }
    groups
}
pub fn parameter_choices(p: &Parameter) -> Vec<String> {
    if p.choices.is_empty() && p.r#type() == ValueType::Boolean {
        return vec!["True".into(), "False".into()];
    }
    p.choices.iter().map(|v| value(v, None)).collect()
}
pub fn expansion(p: &Parameter) -> Option<(&'static str, &'static str)> {
    if p.r#type() == ValueType::List {
        return Some(("", "One list, one case."));
    }
    match p.expansion.as_ref()?.kind.as_ref()? {
        Expansion::Zip(_) => Some(("Zip", "Values are paired by position with the other zipped lists.")),
        Expansion::Cartesian(_) => Some(("Cartesian", "Each value is combined with the other lists' values.")),
        _ => None,
    }
}
pub fn compact_decimal(s: &str) -> String {
    if s.len() <= 12 {
        return s.into();
    }
    compact(s).unwrap_or_else(|| s.into())
}
fn compact(s: &str) -> Option<String> {
    let sign = if s.starts_with('-') { "-" } else { "" };
    let s = &s[sign.len()..];
    let (mantissa, power) = s.split_once(['e', 'E']).unwrap_or((s, "0"));
    let (num, den) = mantissa.split_once('/').unwrap_or((mantissa, "1"));
    let (whole, frac) = num.split_once('.').unwrap_or((num, ""));
    let mut n = format!("{whole}{frac}").parse::<BigUint>().ok()?;
    let mut d = den.parse::<BigUint>().ok()?;
    if d == BigUint::ZERO {
        return None;
    }
    if n == BigUint::ZERO {
        return Some("0".into());
    }
    let ten = BigUint::from(10u32);
    let diff = n.to_string().len() as i64 - d.to_string().len() as i64;
    let mut e = diff + power.parse::<i32>().ok()? as i64 - frac.len() as i64;
    if diff > 0 {
        d *= ten.pow(diff as u32)
    } else {
        n *= ten.pow((-diff) as u32)
    }
    if n < d {
        n *= 10u32;
        e -= 1
    }
    let mut digits = ((n * 100000u32 + &d / 2u32) / d).to_string();
    if digits.len() > 6 {
        digits.pop();
        e += 1
    }
    let exp = !(-4..6).contains(&e);
    if exp {
        digits.insert(1, '.')
    } else if e < 0 {
        digits = format!("0.{}{digits}", "0".repeat((-1 - e) as usize))
    } else {
        digits.insert(e as usize + 1, '.')
    }
    let value = digits.trim_end_matches('0').trim_end_matches('.');
    Some(if exp { format!("{sign}{value}e{e:+}") } else { format!("{sign}{value}") })
}

#[cfg(test)]
mod tests {
    #[test]
    fn units_read_as_symbols() {
        for (ascii, symbol) in
            [("ohm", "Ω"), ("kOhm", "kΩ"), ("us", "µs"), ("uA", "µA"), ("degC", "°C"), ("deg C", "°C"), ("V", "V"), ("ms", "ms"), ("", "")]
        {
            assert_eq!(super::symbol(ascii), symbol, "{ascii}");
        }
        assert_eq!(super::unit("Load", "ohm"), "Load [Ω]");
    }

    use super::*;
    #[test]
    fn wall_clock_offset_crosses_midnight() {
        let offset = time::UtcOffset::from_hms(-3, -30, 0).unwrap();
        let epoch = Timestamp::default();
        assert_eq!(timestamp(&epoch, None, None, None, offset), "1969-12-31 20:30:00");
        assert_eq!(time_of_day(&epoch, offset), "20:30");
    }
    #[test]
    fn compact_digits() {
        for (s, out) in [
            ("9999995000000000000", "1e+19"),
            ("3458764513820540928/3", "1.15292e+18"),
            ("2/300000000000000", "6.66667e-15"),
            ("12345.678901234", "12345.7"),
            ("0.000123456789012", "0.000123457"),
        ] {
            assert_eq!(compact_decimal(s), out)
        }
    }
    #[test]
    fn scales() {
        for (v, s) in [(0., "0 s"), (0.00099999, "1 ms"), (0.05, "50 ms"), (59.5, "1 min"), (80., "1 min 20 s"), (-3661., "-1 h 1 min")] {
            assert_eq!(duration(v).unwrap(), s)
        }
        assert_eq!(number(12345.6789, None, Some(0.01)), "12345.68");
        assert_eq!(title("power_on_the_PSU"), "Power On the PSU");
    }
}
