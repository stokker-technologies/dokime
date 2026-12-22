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
    model::{FileSource, FileValue, Parameter, Value, ValueType, parameter_expansion::Kind as Expansion, value::Kind},
};
use num_bigint::BigUint;
use prost_types::Timestamp;
use time::OffsetDateTime;

pub use dokime_protocol::model::labels::{field, title};

/// An axis title with the unit its whole scale shares.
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
fn scientific(n: f64, d: usize) -> String {
    let s = format!("{n:.d$e}");
    let (m, e) = s.split_once('e').unwrap();
    format!("{m}e{}{e}", if e.starts_with('-') { "" } else { "+" })
}
fn format_kind(f: Option<&ValueFormat>) -> Option<&Format> {
    f?.kind.as_ref()?.kind.as_ref()
}
/// A measured or computed value in `f`, the format its author chose, or with the digits a bin as
/// wide as `increment` needs. Without either it has two decimals, as [`dokime_plots::ticks::number`].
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
        _ => match step {
            None => dokime_plots::ticks::number(n),
            Some(s) if !(1e-3..1e6).contains(&n.abs()) => scientific(n, (log.floor() - s.floor()).clamp(0., 6.) as usize),
            Some(s) => decimal(n, (-s).ceil().clamp(0., 6.) as usize),
        },
    }
}
/// A value as declared or typed, never rounded: every digit that is not an artefact of binary
/// fractions, so 0.1 + 0.2 reads 0.3.
pub fn full(n: f64) -> String {
    if !n.is_finite() {
        return String::new();
    }
    shortest(&format!("{n:.14e}").parse::<f64>().unwrap_or(n))
}
/// A float in full: the fewest digits that read back as the same number.
pub fn shortest(n: &impl std::fmt::Debug) -> String {
    let text = format!("{n:?}");
    text.strip_suffix(".0").map(str::to_owned).unwrap_or(text)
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
/// A measured or computed value: a [`number`] unless it is whole or no number at all.
pub fn measured(v: &Value) -> String {
    let text = value(v, None);
    match numeric(v) {
        Some(n) if text.contains(['.', '/', 'e']) => number(n, None, None),
        _ => text,
    }
}
/// A value in the format `f`, or else in full.
pub fn value(v: &Value, f: Option<&ValueFormat>) -> String {
    match v.kind.as_ref() {
        Some(Kind::Integer(x)) => x.to_string(),
        Some(Kind::UnsignedInteger(x)) => x.to_string(),
        Some(Kind::Exact(x)) => exact(x).unwrap_or_else(|| "-".into()),
        Some(Kind::Number(x)) => {
            if f.is_some() {
                number(*x, f, None)
            } else {
                full(*x)
            }
        }
        Some(Kind::Datetime(t)) => timestamp(t, f, None, None, time::UtcOffset::UTC),
        Some(Kind::Boolean(b)) => b.to_string(),
        Some(Kind::Text(s)) => s.clone(),
        Some(Kind::Data(b)) => serde_json::to_string(b).unwrap(),
        Some(Kind::File(file)) => file.name.clone(),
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
/// A file input in one line: its name, its size and whether it is the default or an upload.
pub fn file(file: &FileValue) -> String {
    format!("{} · {} · {}", file.name, crate::artifacts::size(file.size_bytes), source(file))
}
pub fn source(file: &FileValue) -> &'static str {
    if file.source() == FileSource::Uploaded { "Uploaded" } else { "Default" }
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
    fn numbers_and_titles() {
        assert_eq!(number(12345.6789, None, Some(0.01)), "12345.68");
        assert_eq!(number(12345.6789, None, None), "12345.68");
        let fixed = ValueFormat {
            kind: Some(dokime_protocol::host::ValueFormatKind {
                kind: Some(Format::Fixed(dokime_protocol::host::FixedFormat { decimals: 4 })),
            }),
        };
        assert_eq!(number(12345.6789, Some(&fixed), None), "12345.6789");
        for (n, declared, seen) in [(0.1 + 0.2, "0.3", "0.30"), (1.23456, "1.23456", "1.23"), (868_100_000., "868100000", "868100000")] {
            let v = Value { kind: Some(Kind::Number(n)) };
            assert_eq!((value(&v, None).as_str(), measured(&v).as_str()), (declared, seen));
        }
        let third = dokime_protocol::model::ExactNumber {
            numerator: "10".into(),
            denominator: "3".into(),
            ..Default::default()
        };
        assert_eq!(measured(&Value { kind: Some(Kind::Exact(third)) }), "3.33");
        assert_eq!(title("power_on_the_PSU"), "Power On the PSU");
    }
}
