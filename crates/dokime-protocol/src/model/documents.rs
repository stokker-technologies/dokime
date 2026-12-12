/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Documents

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use prost::Message;
use prost_reflect::{DynamicMessage, ReflectMessage};

// Local Imports
use crate::model::{DataExpression, Document, Section, data_expression, transform_expression};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Document {
    pub fn validate(&self) -> Result<(), String> {
        validate_message(&self.transcode_to_dynamic())?;
        for section in &self.sections {
            validate_repeat(section)?;
        }
        Ok(())
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn validate_message(message: &DynamicMessage) -> Result<(), String> {
    if message.descriptor().full_name() == "dokime.model.v1.DataExpression" {
        return DataExpression::decode(message.encode_to_vec().as_slice()).map_err(|error| error.to_string())?.validate();
    }
    for (_, value) in message.fields() {
        match value {
            prost_reflect::Value::Message(child) => validate_message(child)?,
            prost_reflect::Value::List(children) => {
                for child in children {
                    if let prost_reflect::Value::Message(child) = child {
                        validate_message(child)?;
                    }
                }
            }
            _ => (),
        }
    }
    Ok(())
}

fn validate_repeat(section: &Section) -> Result<(), String> {
    if let Some(repeat) = &section.repeat {
        let expressions = repeat
            .value
            .iter()
            .chain(repeat.order_by.iter())
            .chain(section.cards.iter().flat_map(|card| card.filters.iter().filter_map(|filter| filter.expression.as_ref())));
        if expressions.into_iter().any(row_local) {
            let name = section.metadata.as_ref().map_or("", |metadata| metadata.identifier.as_str());
            return Err(format!("Validate Section '{name}': Remove Row-Local Transforms from Repeat Values, Ordering and Filters"));
        }
    }
    for child in &section.sections {
        validate_repeat(child)?;
    }
    Ok(())
}

fn row_local(expression: &DataExpression) -> bool {
    match expression.kind.as_ref() {
        Some(data_expression::Kind::Transform(transform)) => {
            matches!(transform.kind, Some(transform_expression::Kind::At(_) | transform_expression::Kind::TimeBetween(_)))
                || transform.input.as_deref().is_some_and(row_local)
        }
        Some(data_expression::Kind::Aggregate(aggregate)) => aggregate.input.as_deref().is_some_and(row_local),
        _ => false,
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Card, DocumentFilter, FieldReference, Metadata, SectionRepeat};

    #[test]
    fn repeat_refuses_row_local_values_ordering_and_filters() {
        let sampled = FieldReference::new("readings").field("value").at("status");
        let interval = DataExpression {
            kind: Some(data_expression::Kind::Record(FieldReference::new("status"))),
            ..Default::default()
        }
        .time_between("status");
        for expression in [sampled, interval] {
            for position in 0..3 {
                let mut section = Section {
                    metadata: Some(Metadata::new("events", "Events")),
                    repeat: Some(SectionRepeat::default()),
                    ..Default::default()
                };
                match position {
                    0 => section.repeat.as_mut().unwrap().value = Some(expression.clone()),
                    1 => section.repeat.as_mut().unwrap().order_by = Some(expression.clone().mean()),
                    _ => section.cards.push(Card {
                        filters: vec![DocumentFilter {
                            expression: Some(expression.clone()),
                            ..Default::default()
                        }],
                        ..Default::default()
                    }),
                }
                let document = Document {
                    sections: vec![section],
                    ..Default::default()
                };
                assert!(document.validate().unwrap_err().contains("Section 'events'"));
            }
        }
    }
}
