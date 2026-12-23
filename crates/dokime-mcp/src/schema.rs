/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// JSON Schemas of Protobuf Requests, as Protobuf JSON Writes Them

/* === Imports === */

// Third Party Imports
use prost_reflect::{FieldDescriptor, Kind, MessageDescriptor};
use serde_json::{Map, Value, json};

/* === Public Functions === */

/// The schema of `message` without the fields `hidden` names; nested messages become definitions, so they may recurse.
pub(crate) fn object(message: &MessageDescriptor, hidden: impl Fn(&FieldDescriptor) -> bool) -> Map<String, Value> {
    let mut definitions = Map::new();
    let mut schema = fields(message, &hidden, &mut definitions);
    if !definitions.is_empty() {
        schema.insert("$defs".into(), definitions.into());
    }
    schema
}

/* === Private Functions === */

fn fields(
    message: &MessageDescriptor, hidden: &impl Fn(&FieldDescriptor) -> bool, definitions: &mut Map<String, Value>,
) -> Map<String, Value> {
    let properties = message
        .fields()
        .filter(|field| !hidden(field))
        .map(|field| {
            let value = if field.is_map() {
                let Kind::Message(entry) = field.kind() else { unreachable!("a map holds entries") };
                json!({"type": "object", "additionalProperties": kind(entry.map_entry_value_field().kind(), definitions)})
            } else if field.is_list() {
                json!({"type": "array", "items": kind(field.kind(), definitions)})
            } else {
                kind(field.kind(), definitions)
            };
            (field.name().to_owned(), value)
        })
        .collect::<Map<_, _>>();
    let mut schema = Map::from_iter([
        ("type".to_owned(), "object".into()),
        ("properties".to_owned(), properties.into()),
        ("additionalProperties".to_owned(), false.into()),
    ]);
    let choices = message
        .oneofs()
        .filter(|choice| !choice.is_synthetic())
        .map(|choice| choice.fields().map(|field| field.name().to_owned()).collect::<Vec<_>>().join(", "))
        .collect::<Vec<_>>();
    if !choices.is_empty() {
        schema.insert("description".into(), format!("Set only one of {}.", choices.join("; only one of ")).into());
    }
    schema
}

fn kind(kind: Kind, definitions: &mut Map<String, Value>) -> Value {
    match kind {
        Kind::Double | Kind::Float => json!({"type": "number"}),
        Kind::Int32 | Kind::Sint32 | Kind::Sfixed32 => json!({"type": "integer"}),
        Kind::Uint32 | Kind::Fixed32 => json!({"type": "integer", "minimum": 0}),
        // Protobuf JSON writes 64-bit integers as text and reads both.
        Kind::Int64 | Kind::Sint64 | Kind::Sfixed64 | Kind::Uint64 | Kind::Fixed64 => json!({"type": ["integer", "string"]}),
        Kind::Bool => json!({"type": "boolean"}),
        Kind::String => json!({"type": "string"}),
        Kind::Bytes => json!({"type": "string", "contentEncoding": "base64"}),
        Kind::Enum(choices) => json!({"type": "string", "enum": choices.values().map(|value| value.name().to_owned()).collect::<Vec<_>>()}),
        Kind::Message(message) => match message.full_name() {
            "google.protobuf.Timestamp" => json!({"type": "string", "format": "date-time"}),
            "google.protobuf.Duration" => json!({"type": "string", "description": "Seconds, such as 1.5s."}),
            "google.protobuf.Struct" => json!({"type": "object"}),
            "google.protobuf.ListValue" => json!({"type": "array"}),
            "google.protobuf.Value" => json!({}),
            name => {
                if !definitions.contains_key(name) {
                    // Hold the Name First, So a Message That Contains Itself Ends Here
                    definitions.insert(name.to_owned(), Value::Null);
                    let schema = fields(&message, &|_| false, definitions);
                    definitions.insert(name.to_owned(), schema.into());
                }
                json!({"$ref": format!("#/$defs/{name}")})
            }
        },
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::object;
    use dokime_protocol::model::MapValue;
    use prost_reflect::ReflectMessage;

    #[test]
    fn recursive_values_end_in_definitions() {
        let schema = object(&MapValue::default().descriptor(), |_| false);
        assert_eq!(schema["properties"]["values"]["additionalProperties"]["$ref"], "#/$defs/dokime.model.v1.Value");
        let value = &schema["$defs"]["dokime.model.v1.Value"];
        assert_eq!(value["properties"]["list"]["$ref"], "#/$defs/dokime.model.v1.ValueList");
        assert_eq!(value["properties"]["datetime"]["format"], "date-time");
        assert!(value["description"].as_str().unwrap().starts_with("Set only one of null, boolean"));
        assert_eq!(schema["$defs"]["dokime.model.v1.ValueList"]["properties"]["values"]["items"]["$ref"], "#/$defs/dokime.model.v1.Value");
    }
}
