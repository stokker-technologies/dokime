// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! A value with its unit: the one form every parameter, time, statistic and tile is shown, copied
//! and searched in. Views draw the unit muted, in the value's own font.

use crate::format;
use dokime_protocol::model::{Value, value::Kind};
use std::fmt;

/// A stretch of a quantity's text: a figure, or the unit after it with the gap between them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub unit: bool,
    /// Every digit of `text` counts, so no view shortens it.
    pub verbatim: bool,
    /// What a copy says where `text` is rounded.
    full: Option<String>,
}

impl Span {
    fn new(text: impl Into<String>, unit: bool) -> Self {
        Self {
            text: text.into(),
            unit,
            verbatim: false,
            full: None,
        }
    }
}

/// A value and its unit as text, such as `4 h`, `1 min 20 s` or plain words without a unit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Quantity(Vec<Span>);

impl Quantity {
    /// `text` as it stands, followed by `unit` as its symbol unless either is empty.
    pub fn new(text: impl Into<String>, unit: &str) -> Self {
        let text = text.into();
        let symbol = format::symbol(unit);
        if text.is_empty() {
            return Self::default();
        }
        let mut spans = vec![Span::new(text, false)];
        if !symbol.is_empty() {
            spans.push(Span::new(format!(" {symbol}"), true));
        }
        Self(spans)
    }

    /// A measured or computed value: shown with two decimals, copied in full.
    pub fn measured(value: &Value, unit: &str) -> Self {
        Self::rounded(format::measured(value), format::value(value, None), unit)
    }

    /// `text` as shown for a value that is `full` when copied.
    pub fn rounded(text: String, full: String, unit: &str) -> Self {
        let mut quantity = Self::new(text, unit);
        if let Some(figure) = quantity.0.first_mut().filter(|figure| figure.text != full) {
            figure.full = Some(full);
        }
        quantity
    }

    /// The same quantity with every digit as it stands, for a value whose last digits decide something.
    pub fn verbatim(mut self) -> Self {
        self.0.iter_mut().for_each(|span| span.verbatim = true);
        self
    }

    /// A declared value. A time reads in the units people use (`4 h`, not `14400 s`) when that
    /// loses nothing.
    pub fn of(value: &Value, unit: &str) -> Self {
        let time = |v: &Value| match v.kind {
            Some(Kind::Exact(_) | Kind::UnsignedInteger(_)) => None,
            _ => Self::time(format::numeric(v)?, unit),
        };
        match &value.kind {
            Some(Kind::Boolean(on)) => Self::new(if *on { "True" } else { "False" }, ""),
            Some(Kind::Null(_)) | None => Self::new("-", ""),
            Some(Kind::List(list)) if !list.values.is_empty() => match list.values.iter().map(time).collect::<Option<Vec<_>>>() {
                Some(times) => Self::list(&times),
                None => Self::new(format::value(value, None), unit),
            },
            _ => time(value).unwrap_or_else(|| Self::new(format::value(value, None), unit)),
        }
    }

    /// `n` of a time `unit`, in the units people use; none when `unit` is no time or the short
    /// form would round the value.
    pub fn time(n: f64, unit: &str) -> Option<Self> {
        let seconds = n * second(unit)?;
        let short = Self::duration(seconds)?;
        ((parse(&short.to_string())? - seconds).abs() <= seconds.abs() * 1e-9).then_some(short)
    }

    /// A length of time, rounded to what reads well.
    pub fn duration(seconds: f64) -> Option<Self> {
        if !seconds.is_finite() {
            return None;
        }
        let s = seconds.abs();
        let sign = if seconds < 0. { "-" } else { "" };
        if s == 0. {
            return Some(Self::new("0", "s"));
        }
        for (scale, limit, unit) in [(1e-6, 0.001, "µs"), (0.001, 1., "ms"), (1., 59.5, "s")] {
            if s < limit {
                let v = format!("{:.2e}", s / scale).parse::<f64>().ok()?;
                if v * scale < limit {
                    return Some(Self::new(format!("{sign}{v}"), unit));
                }
            }
        }
        let s = s.round() as u64;
        let (a, b, large, small) = if s < 3600 { (s / 60, s % 60, "min", "s") } else { (s / 3600, s / 60 % 60, "h", "min") };
        let mut whole = Self::new(format!("{sign}{a}"), large);
        if b != 0 {
            whole.0.extend(Self::new(format!(" {b}"), small).0);
        }
        Some(whole)
    }

    /// `[1, 2] s` when every item has the same unit, else `[30 s, 1 min]`.
    fn list(items: &[Self]) -> Self {
        let same = items.iter().all(|item| item.0.len() == 2 && item.0[1] == items[0].0[1]);
        let plain = |text: &str| Span::new(text, false);
        if same {
            let figures = items.iter().map(|item| item.0[0].text.as_str()).collect::<Vec<_>>().join(", ");
            return Self(vec![plain(&format!("[{figures}]")), items[0].0[1].clone()]);
        }
        let inner = Self::join(items.iter().cloned(), ", ");
        Self([vec![plain("[")], inner.0, vec![plain("]")]].concat())
    }

    /// The quantities that say something, `separator` between them.
    pub fn join(items: impl IntoIterator<Item = Self>, separator: &str) -> Self {
        let mut spans: Vec<Span> = vec![];
        for item in items.into_iter().filter(|item| !item.is_empty()) {
            if !spans.is_empty() {
                spans.push(Span::new(separator, false));
            }
            spans.extend(item.0);
        }
        Self(spans)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn spans(&self) -> &[Span] {
        &self.0
    }
}

impl From<String> for Quantity {
    fn from(text: String) -> Self {
        Self::new(text, "")
    }
}

impl From<&str> for Quantity {
    fn from(text: &str) -> Self {
        Self::new(text, "")
    }
}

/// The quantity in full, as it is copied.
impl fmt::Display for Quantity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|span| f.write_str(span.full.as_ref().unwrap_or(&span.text)))
    }
}

/// How many seconds one of a time `unit` lasts.
fn second(unit: &str) -> Option<f64> {
    Some(match format::symbol(unit).as_str() {
        "µs" => 1e-6,
        "ms" => 1e-3,
        "s" => 1.,
        "min" => 60.,
        "h" => 3600.,
        _ => return None,
    })
}

/// The seconds a time typed with its units stands for, such as `4 h`, `1 min 20 s` or `250ms`.
fn parse(text: &str) -> Option<f64> {
    let text = text.trim();
    let (sign, mut rest) = text.strip_prefix('-').map_or((1., text), |rest| (-1., rest.trim_start()));
    if rest.is_empty() {
        return None;
    }
    let mut seconds = 0.;
    while !rest.is_empty() {
        let (figure, after) = rest.split_at(rest.find(|c: char| !c.is_ascii_digit() && c != '.')?);
        let after = after.trim_start();
        let (unit, after) = after.split_at(after.find(|c: char| !c.is_alphabetic()).unwrap_or(after.len()));
        seconds += figure.parse::<f64>().ok()? * second(unit)?;
        rest = after.trim_start();
    }
    Some(sign * seconds)
}

/// Text typed for a value declared in a time `unit`: `4 h` for a value in seconds is `14400`. Text
/// without units, or for any other unit, stays as it is.
pub fn typed(text: &str, unit: &str) -> String {
    let bare = || Some(format!("{:.12e}", parse(text)? / second(unit)?).parse::<f64>().ok()?.to_string());
    bare().unwrap_or_else(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dokime_protocol::model::ValueList;

    fn number(n: f64) -> Value {
        Value { kind: Some(Kind::Number(n)) }
    }

    #[test]
    fn durations() {
        for (v, s) in [(0., "0 s"), (0.00099999, "1 ms"), (0.05, "50 ms"), (59.5, "1 min"), (80., "1 min 20 s"), (-3661., "-1 h 1 min")] {
            assert_eq!(Quantity::duration(v).unwrap().to_string(), s)
        }
    }

    #[test]
    fn declared_values_never_round() {
        for (n, unit, text) in
            [(14400., "s", "4 h"), (0.25, "s", "250 ms"), (3661., "s", "3661 s"), (12.345, "s", "12.345 s"), (300., "Mb/s", "300 Mb/s")]
        {
            assert_eq!(Quantity::of(&number(n), unit).to_string(), text);
        }
        let list = |items: &[f64]| Value {
            kind: Some(Kind::List(ValueList {
                values: items.iter().map(|n| number(*n)).collect(),
            })),
        };
        assert_eq!(Quantity::of(&list(&[3600., 7200.]), "s").to_string(), "[1, 2] h");
        assert_eq!(Quantity::of(&list(&[30., 60.]), "s").to_string(), "[30 s, 1 min]");
        let units = Quantity::of(&list(&[30., 60.]), "s").spans().iter().filter(|s| s.unit).map(|s| s.text.clone()).collect::<Vec<_>>();
        assert_eq!(units, [" s", " min"]);
    }

    #[test]
    fn measured_values_round_for_the_eye_only() {
        let voltage = Quantity::measured(&number(-325.2691), "V");
        assert_eq!(voltage.spans().iter().map(|span| span.text.as_str()).collect::<String>(), "-325.27 V");
        assert_eq!(voltage.to_string(), "-325.2691 V");
    }

    #[test]
    fn typed_times_convert_back() {
        for (text, unit, bare) in [
            ("4 h", "s", "14400"),
            ("1 min 20 s", "s", "80"),
            ("250ms", "s", "0.25"),
            ("2 s", "ms", "2000"),
            ("-1 min", "s", "-60"),
            ("20", "s", "20"),
            ("4 h", "V", "4 h"),
            ("bad", "s", "bad"),
        ] {
            assert_eq!(typed(text, unit), bare, "{text}");
        }
    }
}
