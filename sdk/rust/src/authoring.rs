/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Declaration Identifiers

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

use std::any::{self, TypeId};

// Third Party Imports

// Local Imports

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub(crate) fn code_name<T>(type_name: bool) -> String {
    // A Closure Is Anonymous; a Function Declared Inside One, Such as in an Async Test, Keeps Its Own Name.
    let full = any::type_name::<T>();
    if full.starts_with("fn(") || full.rsplit("::").next().is_some_and(|last| last.starts_with("{{closure}}")) {
        return String::new();
    }
    let name = short_name::<T>();
    let name = if type_name {
        name.strip_suffix("TestTemplate").or_else(|| name.strip_suffix("Plugin")).or_else(|| name.strip_suffix("Suite")).unwrap_or(name)
    } else {
        name
    };
    build_identifier("", name, true)
}

/// Which Function a Handler Is; Function Pointers of One Signature Share a Type, so They Name None.
pub(crate) fn function<H: 'static>() -> Option<TypeId> {
    let name = any::type_name::<H>();
    (!name.starts_with("fn(") && !name.starts_with("for<")).then(TypeId::of::<H>)
}

pub(crate) fn build_identifier(parent: &str, name: &str, generated: bool) -> String {
    let local = if generated {
        let characters = name.chars().collect::<Vec<_>>();
        let mut result = String::new();
        for (index, character) in characters.iter().copied().enumerate() {
            let previous = index.checked_sub(1).map(|index| characters[index]);
            let next = characters.get(index + 1);
            let boundary = character.is_uppercase()
                && previous.is_some_and(|previous| {
                    previous.is_lowercase()
                        || previous.is_numeric()
                        || (previous.is_uppercase() && next.is_some_and(|next| next.is_lowercase()))
                });
            if boundary && !result.ends_with('_') {
                result.push('_');
            }
            result.extend(character.to_lowercase());
        }
        result
    } else {
        name.into()
    };
    if parent.is_empty() { local } else { format!("{parent}.{local}") }
}

/// The Identifier a Declaration Has Under `parent`; One Already Under the Plugin, or Empty, Stays as Written.
pub(crate) fn member(plugin: &str, parent: &str, local: &str) -> String {
    if local.is_empty() || local.starts_with(&format!("{plugin}.")) { local.into() } else { build_identifier(parent, local, false) }
}

pub(crate) fn plugin_member(plugin: &str, local: &str) -> String {
    member(plugin, plugin, local)
}

pub(crate) fn type_label<T>() -> String {
    let name = short_name::<T>();
    let name =
        name.strip_suffix("TestTemplate").or_else(|| name.strip_suffix("Plugin")).or_else(|| name.strip_suffix("Suite")).unwrap_or(name);
    let characters = name.chars().collect::<Vec<_>>();
    let mut separated = String::new();
    for (index, character) in characters.iter().copied().enumerate() {
        let previous = index.checked_sub(1).map(|index| characters[index]);
        let next = characters.get(index + 1);
        let boundary = character.is_uppercase()
            && previous.is_some_and(|previous| {
                previous.is_lowercase()
                    || previous.is_numeric()
                    || (previous.is_uppercase() && next.is_some_and(|next| next.is_lowercase()))
            });
        if boundary {
            separated.push(' ');
        }
        separated.push(if character == '_' { ' ' } else { character });
    }
    let words = separated.split_whitespace().collect::<Vec<_>>();
    words
        .iter()
        .enumerate()
        .map(|(index, word)| {
            if word.chars().all(|character| !character.is_alphabetic() || character.is_uppercase()) {
                return (*word).into();
            }
            let word = word.to_lowercase();
            if index != 0
                && index + 1 != words.len()
                && matches!(
                    word.as_str(),
                    "a" | "an"
                        | "the"
                        | "and"
                        | "but"
                        | "or"
                        | "nor"
                        | "as"
                        | "at"
                        | "by"
                        | "for"
                        | "in"
                        | "of"
                        | "on"
                        | "per"
                        | "to"
                        | "via"
                )
            {
                return word;
            }
            let mut characters = word.chars();
            characters.next().map_or_else(String::new, |first| first.to_uppercase().collect::<String>() + characters.as_str())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/* === Private Functions === */

/// The Type's Own Name Without Its Module Path or Generic Arguments, as Python's `__name__`.
fn short_name<T>() -> &'static str {
    any::type_name::<T>().split('<').next().unwrap_or_default().rsplit("::").next().unwrap_or_default()
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{build_identifier, code_name, member, plugin_member, type_label};
    struct HTTPAccuracySuite;
    struct VoltageAccuracyTestTemplate;
    struct NumberOfRowsPlugin;
    struct LevelObserver<T>(T);
    #[test]
    fn names_follow_code_boundaries_and_preserve_explicit_identifiers() {
        assert_eq!(code_name::<HTTPAccuracySuite>(true), "http_accuracy");
        assert_eq!(type_label::<HTTPAccuracySuite>(), "HTTP Accuracy");
        assert_eq!(type_label::<NumberOfRowsPlugin>(), "Number of Rows");
        assert_eq!(code_name::<NumberOfRowsPlugin>(true), "number_of_rows");
        assert_eq!(code_name::<HTTPAccuracySuite>(false), "http_accuracy_suite");
        assert_eq!(code_name::<VoltageAccuracyTestTemplate>(true), "voltage_accuracy");
        assert_eq!(code_name::<LevelObserver<HTTPAccuracySuite>>(true), "level_observer");
        for name in ["ReadVoltage", "readVoltage", "read_voltage"] {
            assert_eq!(build_identifier("accuracy.voltage", name, true), "accuracy.voltage.read_voltage");
        }
        assert_eq!(build_identifier("chosen", "RMS", false), "chosen.RMS");
        // The Plugin's Prefix Is Added Once, Also for a Suite Named Like Its Plugin.
        assert_eq!(plugin_member("bench", "climate"), "bench.climate");
        assert_eq!(plugin_member("bench", "bench.climate"), "bench.climate");
        assert_eq!(plugin_member("bench", "bench"), "bench.bench");
        assert_eq!(plugin_member("bench", "bench_two.climate"), "bench.bench_two.climate");
        assert_eq!(member("bench", "bench.climate", "soak"), "bench.climate.soak");
        assert_eq!(member("bench", "bench.climate", "bench.climate.soak"), "bench.climate.soak");
        fn name_of<H>(_: &H) -> String {
            code_name::<H>(false)
        }
        let nested = || {
            fn read_voltage() {}
            name_of(&read_voltage)
        };
        assert_eq!((nested(), name_of(&|| ())), ("read_voltage".into(), String::new()));
    }
}
