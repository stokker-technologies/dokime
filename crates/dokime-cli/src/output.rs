/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Human and Structured Protocol Output

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{fmt::Display, io::Write};

// Third Party Imports
use prost_reflect::{DynamicMessage, FieldDescriptor, Kind, ReflectMessage, SerializeOptions, Value};
use prost_types::{Duration, Timestamp};

// Local Imports
use dokime_presentation::format;

/* === Constants === */

/// Read Positions, Receipts and Digests Only Help Programs, Which Read the JSON Output.
const PLUMBING: [&str; 5] = ["at", "next_page_token", "observed_cursor", "receipt", "resolved_at"];

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub(crate) fn value<T: ReflectMessage>(message: &T) -> crate::Result<serde_json::Value> {
    Ok(serde_json::from_slice(&encode(message)?)?)
}

/// Prints One Line, Reporting a Closed Pipe Instead of Panicking on It.
pub(crate) fn line(text: impl Display) -> crate::Result<()> {
    writeln!(std::io::stdout(), "{text}").map_err(crate::error::Error::Output)
}

pub(crate) fn print<T: ReflectMessage>(message: &T, json: bool) -> crate::Result<()> {
    if json {
        return line(String::from_utf8(encode(message)?)?);
    }
    let mut dynamic = DynamicMessage::new(message.descriptor());
    dynamic.transcode_from(message)?;
    line(outline(&dynamic).join("\n"))
}

/// Prints Rows Under Their Headings, Each Column as Wide as Its Widest Cell.
pub(crate) fn table<const N: usize>(headings: [&str; N], rows: &[[String; N]]) -> crate::Result<()> {
    let widths: [usize; N] =
        std::array::from_fn(|column| rows.iter().map(|row| row[column].chars().count()).chain([headings[column].len()]).max().unwrap_or(0));
    for row in std::iter::once(headings.map(str::to_owned)).chain(rows.iter().cloned()) {
        let cells: Vec<_> = row.iter().zip(widths).map(|(cell, width)| format!("{cell:width$}")).collect();
        line(cells.join("  ").trim_end())?;
    }
    Ok(())
}

pub(crate) fn time(time: Option<&Timestamp>) -> String {
    time.map_or_else(|| "-".into(), |time| Timestamp { nanos: 0, ..*time }.to_string())
}

/* === Private Functions === */

fn encode<T: ReflectMessage>(message: &T) -> crate::Result<Vec<u8>> {
    let mut dynamic = DynamicMessage::new(message.descriptor());
    dynamic.transcode_from(message)?;
    let mut bytes = Vec::new();
    let options = SerializeOptions::new().use_proto_field_name(true);
    dynamic.serialize_with_options(&mut serde_json::Serializer::new(&mut bytes), &options)?;
    Ok(bytes)
}

/// A Message as Indented `Label: Value` Lines, Without the Fields Only Programs Need.
fn outline(message: &DynamicMessage) -> Vec<String> {
    let mut lines = Vec::new();
    for (field, value) in message.fields() {
        if PLUMBING.contains(&field.name()) || matches!(field.kind(), Kind::Bytes) {
            continue;
        }
        let label = format::field(field.name(), "").0;
        match value {
            Value::List(items) if items.iter().all(|item| text(&field, item).is_some()) => {
                let items: Vec<_> = items.iter().filter_map(|item| text(&field, item)).collect();
                lines.push(format!("{label}: {}", items.join(", ")));
            }
            Value::List(items) => {
                lines.push(format!("{label}:"));
                for item in items {
                    let nested = item.as_message().map(outline).unwrap_or_default();
                    lines.extend(
                        nested.iter().enumerate().map(|(index, line)| format!("{}{line}", if index == 0 { "  - " } else { "    " })),
                    );
                }
            }
            Value::Map(entries) => {
                let kind = field.kind();
                let Some(field) = kind.as_message().map(|entry| entry.map_entry_value_field()) else { continue };
                let mut entries: Vec<_> =
                    entries.iter().map(|(key, value)| (key.as_str().map_or_else(|| format!("{key:?}"), str::to_owned), value)).collect();
                entries.sort_by(|left, right| left.0.cmp(&right.0));
                lines.push(format!("{label}:"));
                for (key, value) in entries {
                    nest(&mut lines, "  ", &key, &field, value);
                }
            }
            value => nest(&mut lines, "", &label, &field, value),
        }
    }
    lines
}

fn nest(lines: &mut Vec<String>, indent: &str, label: &str, field: &FieldDescriptor, value: &Value) {
    if let Some(text) = text(field, value) {
        lines.push(format!("{indent}{label}: {text}"));
    } else if let Some(nested) = value.as_message().map(outline).filter(|nested| !nested.is_empty()) {
        lines.push(format!("{indent}{label}:"));
        lines.extend(nested.iter().map(|line| format!("{indent}  {line}")));
    }
}

/// A Value That Fits on Its Label's Line; a File Shows Only Its Name.
fn text(field: &FieldDescriptor, value: &Value) -> Option<String> {
    Some(match value {
        Value::Message(message) => match message.descriptor().full_name() {
            "google.protobuf.Timestamp" => time(Some(&message.transcode_to::<Timestamp>().ok()?)),
            "google.protobuf.Duration" => message.transcode_to::<Duration>().ok()?.to_string(),
            "dokime.model.v1.Value" => format::value(&message.transcode_to::<dokime::Value>().ok()?, None),
            _ => return None,
        },
        Value::EnumNumber(number) => {
            let kind = field.kind();
            let choices = kind.as_enum()?;
            // Every Choice Repeats Its Enum's Name, Which the Zero Choice Spells Out.
            let zero = choices.get_value(0)?;
            let prefix = zero.name().strip_suffix("UNSPECIFIED").unwrap_or_default();
            match choices.get_value(*number) {
                Some(choice) => format::title(&choice.name().strip_prefix(prefix).unwrap_or(choice.name()).to_lowercase()),
                None => number.to_string(),
            }
        }
        Value::String(text) => text.clone(),
        Value::Bool(value) => (if *value { "Yes" } else { "No" }).into(),
        Value::I32(value) => value.to_string(),
        Value::I64(value) => value.to_string(),
        Value::U32(value) => value.to_string(),
        Value::U64(value) => value.to_string(),
        Value::F32(value) => value.to_string(),
        Value::F64(value) => value.to_string(),
        Value::Bytes(_) | Value::List(_) | Value::Map(_) => return None,
    })
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{outline, value};
    use dokime::value::Kind;
    use dokime::{ExactNumber, Metadata, Value};
    use dokime_client_internal::{CycleStatus, CycleSummary, CyclesListResponse};
    use prost_reflect::{DynamicMessage, ReflectMessage};

    #[test]
    fn output_preserves_wide_integers_and_exact_rationals() -> crate::Result<()> {
        let integer = Value {
            kind: Some(Kind::UnsignedInteger(u64::MAX)),
        };
        let encoded = value(&integer)?;
        assert_eq!(encoded["unsigned_integer"], u64::MAX.to_string());

        let exact = ExactNumber {
            negative: true,
            numerator: "18446744073709551617".into(),
            denominator: "3".into(),
        };
        let rational = Value { kind: Some(Kind::Exact(exact.clone())) };
        let encoded = value(&rational)?;
        assert_eq!(encoded["exact"]["negative"], exact.negative);
        assert_eq!(encoded["exact"]["numerator"], exact.numerator);
        assert_eq!(encoded["exact"]["denominator"], exact.denominator);
        Ok(())
    }
    #[test]
    fn outline_reads_as_labels_and_plain_values() -> crate::Result<()> {
        let attributes = [("limit".to_owned(), Value { kind: Some(Kind::Number(95.0)) })].into();
        let page = CyclesListResponse {
            cycles: vec![CycleSummary {
                cycle_id: "cycle".into(),
                metadata: Some(Metadata {
                    label: "Rev C".into(),
                    attributes,
                    ..Default::default()
                }),
                status: CycleStatus::Running as i32,
                created_at: Some(prost_types::Timestamp { seconds: 0, nanos: 5 }),
                ..Default::default()
            }],
            next_page_token: "token".into(),
            ..Default::default()
        };
        let mut message = DynamicMessage::new(page.descriptor());
        message.transcode_from(&page)?;
        assert_eq!(
            outline(&message),
            [
                "Cycles:",
                "  - Cycle Id: cycle",
                "    Metadata:",
                "      Label: Rev C",
                "      Attributes:",
                "        limit: 95",
                "    Status: Running",
                "    Created At: 1970-01-01T00:00:00Z",
            ]
        );
        Ok(())
    }
}
