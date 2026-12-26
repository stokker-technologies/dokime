/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Prompt Validation

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{HashMap, HashSet};

// Third Party Imports

// Local Imports
use crate::host::planning::settle;
use crate::{Error, Result};
use dokime_protocol::model::Parameter;
use dokime_protocol::model::PromptDefinition;
use dokime_protocol::model::Value;
use dokime_protocol::model::ValueType;
use dokime_protocol::model::parameter_expression;
use dokime_protocol::model::value::Kind;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Refuse a Question No Operator Could Answer.
pub(crate) fn declared(prompt: &PromptDefinition) -> Result<()> {
    let refuse = |reason: &str| Err(Error::Invalid(format!("Create Prompt: {reason}")));
    let mut names = HashSet::new();
    for field in &prompt.fields {
        let label = label(field);
        if !field.metadata.as_ref().is_some_and(|metadata| !metadata.identifier.is_empty() && names.insert(&metadata.identifier)) {
            return refuse(&format!("Give Field {label} a Name of Its Own"));
        }
        let kind = if field.r#type() == ValueType::List { field.element_type() } else { field.r#type() };
        if !matches!(kind, ValueType::Boolean | ValueType::Integer | ValueType::UnsignedInteger | ValueType::Number | ValueType::Text) {
            return refuse(&format!("Ask for a Boolean, a Number, a Text or a List of Them in Field {label}"));
        }
        if field.expansion.is_some() || field.expression.as_ref().is_some_and(|_| stated(field).is_none()) {
            return refuse(&format!("Give Field {label} One Value to Open With"));
        }
    }
    if !prompt.choices.is_empty() && !prompt.fields.is_empty() {
        return refuse("Ask for Fields or Offer Choices, Not Both");
    }
    if prompt.choices.iter().any(|choice| choice.trim().is_empty())
        || prompt.choices.iter().collect::<HashSet<_>>().len() != prompt.choices.len()
    {
        return refuse("Give Each Choice a Label of Its Own");
    }
    Ok(())
}

/// The Complete Values of a Submitted Answer: Each Field as Given, or as the Form Opened With It.
pub(crate) fn submitted(prompt: &PromptDefinition, choice: &str, mut given: HashMap<String, Value>) -> Result<HashMap<String, Value>> {
    let refuse = |reason: String| Err(Error::Invalid(format!("Answer Prompt: {reason}")));
    if prompt.choices.is_empty() && !choice.is_empty() {
        return refuse("Submit the Form Without a Choice".into());
    }
    if !prompt.choices.is_empty() && !prompt.choices.iter().any(|offered| offered == choice) {
        return refuse(format!("Choose One of {}", prompt.choices.join(", ")));
    }
    let mut values = HashMap::new();
    for field in &prompt.fields {
        let name = field.metadata.as_ref().map(|metadata| metadata.identifier.clone()).unwrap_or_default();
        let Some(mut value) = given.remove(&name).or_else(|| stated(field).cloned()) else {
            if field.required {
                return refuse(format!("Enter {}", label(field)));
            }
            continue;
        };
        if field.required && matches!(value.kind, None | Some(Kind::Null(_))) {
            return refuse(format!("Enter {}", label(field)));
        }
        if let Err(expected) = settle(field, &mut value) {
            return refuse(expected);
        }
        values.insert(name, value);
    }
    if let Some(unknown) = given.keys().min() {
        return refuse(format!("Remove {unknown}, Which the Form Does Not Ask For"));
    }
    Ok(values)
}

/* === Private Functions === */

fn stated(field: &Parameter) -> Option<&Value> {
    match field.expression.as_ref()?.kind.as_ref()? {
        parameter_expression::Kind::Literal(value) => Some(value),
        _ => None,
    }
}

fn label(field: &Parameter) -> &str {
    let Some(metadata) = &field.metadata else { return "Without a Name" };
    if metadata.label.is_empty() { &metadata.identifier } else { &metadata.label }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;
    use dokime_protocol::model::{Metadata, Null, ParameterExpression};

    fn value(kind: Kind) -> Value {
        Value { kind: Some(kind) }
    }

    fn field(name: &str, label: &str, kind: ValueType, stated: Option<Kind>) -> Parameter {
        Parameter {
            metadata: Some(Metadata::new(name, label)),
            r#type: kind as i32,
            required: true,
            expression: stated.map(|kind| ParameterExpression {
                kind: Some(parameter_expression::Kind::Literal(value(kind))),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn a_form_keeps_what_it_opened_with_and_names_what_is_missing() {
        let mut supply = field("supply", "Supply Voltage", ValueType::Number, None);
        supply.max = Some(30.0);
        let mut remark = field("remark", "Remark", ValueType::Text, Some(Kind::Text("Before".into())));
        remark.required = false;
        let prompt = PromptDefinition {
            fields: vec![supply, field("passed", "Passed", ValueType::Boolean, Some(Kind::Boolean(false))), remark],
            ..Default::default()
        };
        declared(&prompt).unwrap();
        let answer = |given: &[(&str, Kind)]| {
            submitted(&prompt, "", given.iter().map(|(name, kind)| ((*name).into(), value(kind.clone()))).collect())
        };
        let refusal = |given: &[(&str, Kind)]| answer(given).unwrap_err().to_string();

        // A Whole Number Fits a Number Field; the Rest Keeps Its Opening Value.
        let values = answer(&[("supply", Kind::Integer(12))]).unwrap();
        assert_eq!(values["supply"], value(Kind::Number(12.0)));
        assert_eq!((&values["passed"], &values["remark"]), (&value(Kind::Boolean(false)), &value(Kind::Text("Before".into()))));
        // An Optional Field Can Be Cleared.
        let values = answer(&[("supply", Kind::Integer(12)), ("remark", Kind::Null(Null {}))]).unwrap();
        assert_eq!(values["remark"], value(Kind::Null(Null {})));

        assert_eq!(refusal(&[]), "Answer Prompt: Enter Supply Voltage");
        assert_eq!(refusal(&[("supply", Kind::Null(Null {}))]), "Answer Prompt: Enter Supply Voltage");
        assert!(refusal(&[("supply", Kind::Number(31.0))]).contains("Enter number for Supply Voltage of at most 30"));
        assert!(refusal(&[("supply", Kind::Number(12.0)), ("other", Kind::Boolean(true))]).contains("Remove other"));
    }

    #[test]
    fn a_question_takes_only_an_offered_choice() {
        let prompt = PromptDefinition {
            choices: vec!["Yes".into(), "No".into()],
            ..Default::default()
        };
        declared(&prompt).unwrap();
        assert!(submitted(&prompt, "Yes", HashMap::new()).unwrap().is_empty());
        assert_eq!(submitted(&prompt, "", HashMap::new()).unwrap_err().to_string(), "Answer Prompt: Choose One of Yes, No");
        let repeated = PromptDefinition {
            choices: vec!["Yes".into(), "Yes".into()],
            ..Default::default()
        };
        assert!(declared(&repeated).is_err());
        let file = PromptDefinition {
            fields: vec![field("photo", "Photo", ValueType::File, None)],
            ..Default::default()
        };
        assert!(declared(&file).unwrap_err().to_string().contains("Field Photo"));
    }
}
