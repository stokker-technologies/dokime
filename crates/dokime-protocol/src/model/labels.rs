// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Display names shared by the host's trace choices and readers.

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
        [
            "V", "mV", "kV", "A", "mA", "µA", "W", "mW", "kW", "Wh", "kWh", "Hz", "kHz", "MHz", "K", "s", "ms", "ns", "m", "mm", "cm",
            "km", "J", "VA", "Ah", "rpm",
        ]
        .into_iter()
        .find(|s| suffix.eq_ignore_ascii_case(s))
        .unwrap_or_default()
    } else {
        unit
    };
    let key = if suffix.eq_ignore_ascii_case(symbol) { name } else { key };
    (title(key), symbol.to_owned())
}
