// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use dokime_presentation::format;
use dokime_sdk::{Null, Parameter, Value, ValueType, parameter_expression, value::Kind};

/// What a field's text answers.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Answer {
    /// The field stays as the form opened with it.
    Kept,
    Given(Box<Value>),
    /// The field must be answered and is blank.
    Missing,
    Invalid(String),
}

/// The text a field opens with.
pub(super) fn opening(field: &Parameter) -> String {
    stated(field).map(text).unwrap_or_default()
}

pub(super) fn text(value: &Value) -> String {
    if matches!(value.kind, None | Some(Kind::Null(_))) { String::new() } else { format::value(value, None) }
}

fn stated(field: &Parameter) -> Option<&Value> {
    match field.expression.as_ref()?.kind.as_ref()? {
        parameter_expression::Kind::Literal(value) => Some(value),
        _ => None,
    }
}

pub(super) fn read(field: &Parameter, raw: &str) -> Answer {
    let stated = stated(field);
    if stated.is_some() && raw == opening(field) {
        return Answer::Kept;
    }
    let text = field.r#type() == ValueType::Text;
    if raw.trim().is_empty() {
        return match stated {
            Some(_) if text => given(Kind::Text(String::new())),
            _ if field.required => Answer::Missing,
            Some(_) => given(Kind::Null(Null {})),
            None => Answer::Kept,
        };
    }
    match crate::parameters::parse(field, if text { raw } else { raw.trim() }).and_then(|mut values| values.pop()) {
        Some(value) => Answer::Given(Box::new(value)),
        None => Answer::Invalid(expected(field)),
    }
}

fn given(kind: Kind) -> Answer {
    Answer::Given(Box::new(Value { kind: Some(kind) }))
}

fn expected(field: &Parameter) -> String {
    let kind = match field.r#type() {
        ValueType::Integer => "a whole number",
        ValueType::UnsignedInteger => "a whole number of 0 or more",
        ValueType::Number => "a number",
        ValueType::List => "values separated by commas",
        _ => "one of the offered values",
    };
    let range = match (field.min, field.max) {
        (Some(min), Some(max)) => format!(" from {min} to {max}"),
        (Some(min), None) => format!(" of at least {min}"),
        (None, Some(max)) => format!(" of at most {max}"),
        (None, None) => String::new(),
    };
    format!("Enter {kind}{range}.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use dokime_sdk::ParameterExpression;

    fn field(kind: ValueType, required: bool, stated: Option<Kind>) -> Parameter {
        Parameter {
            r#type: kind as i32,
            required,
            expression: stated.map(|kind| ParameterExpression {
                kind: Some(parameter_expression::Kind::Literal(Value { kind: Some(kind) })),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn a_blank_field_is_missing_only_when_it_must_be_answered() {
        assert_eq!(read(&field(ValueType::Text, true, None), " "), Answer::Missing);
        assert_eq!(read(&field(ValueType::Number, false, None), ""), Answer::Kept);
        // A Prefilled Note Can Be Emptied; a Prefilled Number Must Be Replaced.
        assert_eq!(read(&field(ValueType::Text, true, Some(Kind::Text("Before".into()))), ""), given(Kind::Text(String::new())));
        assert_eq!(read(&field(ValueType::Number, true, Some(Kind::Number(1.5))), ""), Answer::Missing);
        assert_eq!(read(&field(ValueType::Number, false, Some(Kind::Number(1.5))), ""), given(Kind::Null(Null {})));
    }

    #[test]
    fn an_answer_takes_the_declared_type_and_limits() {
        let mut count = field(ValueType::Integer, true, Some(Kind::Integer(3)));
        count.min = Some(1.0);
        count.max = Some(5.0);
        assert_eq!(read(&count, "3"), Answer::Kept);
        assert_eq!(read(&count, " 4 "), given(Kind::Integer(4)));
        assert_eq!(read(&count, "6"), Answer::Invalid("Enter a whole number from 1 to 5.".into()));
        assert_eq!(read(&field(ValueType::Boolean, true, None), "true"), given(Kind::Boolean(true)));
    }
}
