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
