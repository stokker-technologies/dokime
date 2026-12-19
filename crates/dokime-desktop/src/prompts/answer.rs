// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use dokime_presentation::format;
use dokime_sdk::{PromptField, PromptFieldKind as Field, Value, ValueList, ValueType, value::Kind};

pub(super) fn kind(field: &PromptField) -> Field {
    match field.kind() {
        Field::Unspecified => match field.r#type() {
            ValueType::Boolean => Field::Boolean,
            ValueType::Integer | ValueType::UnsignedInteger => Field::Integer,
            ValueType::Number => Field::Float,
            _ => Field::Text,
        },
        k => k,
    }
}

pub(super) fn text(v: &Value) -> String {
    match v.kind.as_ref() {
        Some(Kind::Number(n)) => n.to_string(),
        Some(Kind::Null(_)) | None => String::new(),
        _ => format::value(v, None),
    }
}

fn number_order(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    let integer = |v: &Value| match v.kind {
        Some(Kind::Integer(i)) => Some(i128::from(i)),
        Some(Kind::UnsignedInteger(i)) => Some(i128::from(i)),
        _ => None,
    };
    if let (Some(a), Some(b)) = (integer(a), integer(b)) {
        return Some(a.cmp(&b));
    }
    format::numeric(a)?.partial_cmp(&format::numeric(b)?)
}

pub(super) fn parse(field: &PromptField, items: Vec<String>) -> Result<Option<Value>, String> {
    let rules = field.validation.clone().unwrap_or_default();
    if field.multiple {
        let min = rules.min_items.unwrap_or(u64::from(field.required));
        if (items.len() as u64) < min {
            return Err(format!("Choose at least {min} values."));
        }
        if let Some(max) = rules.max_items
            && items.len() as u64 > max
        {
            return Err(format!("Choose at most {max} values."));
        }
    }
    let mut values = vec![];
    for item in items {
        let s = item.trim();
        if s.is_empty() && field.required {
            return Err("Enter a value.".into());
        }
        if item.is_empty() && !field.required && !field.multiple {
            return Ok(None);
        }
        let value = match kind(field) {
            Field::Boolean => Kind::Boolean(s == "true"),
            Field::Integer if field.r#type() == ValueType::UnsignedInteger => {
                Kind::UnsignedInteger(s.parse().map_err(|_| "Enter a nonnegative integer.")?)
            }
            Field::Integer => Kind::Integer(s.parse().map_err(|_| "Enter a whole number.")?),
            Field::Float => Kind::Number(s.parse::<f64>().ok().filter(|n| n.is_finite()).ok_or("Enter a finite number.")?),
            Field::Choice => {
                let choice = field.choices.iter().find(|v| text(v) == item).ok_or("Choose an offered value.")?;
                if values.contains(choice) {
                    return Err("Choose each value only once.".into());
                }
                choice.kind.clone().ok_or("Choose a value.")?
            }
            _ => Kind::Text(item),
        };
        if let Kind::Text(s) = &value {
            let n = s.chars().count() as u64;
            if let Some(min) = rules.min_length
                && n < min
            {
                return Err(format!("Enter at least {min} characters."));
            }
            if let Some(max) = rules.max_length
                && n > max
            {
                return Err(format!("Enter at most {max} characters."));
            }
        }
        let v = Value { kind: Some(value) };
        if let Some(min) = &rules.minimum
            && number_order(&v, min) == Some(std::cmp::Ordering::Less)
        {
            return Err(format!("Enter at least {}.", text(min)));
        }
        if let Some(max) = &rules.maximum
            && number_order(&v, max) == Some(std::cmp::Ordering::Greater)
        {
            return Err(format!("Enter at most {}.", text(max)));
        }
        values.push(v);
    }
    Ok(if field.multiple {
        Some(Value {
            kind: Some(Kind::List(ValueList { values })),
        })
    } else {
        values.pop()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_choices_preserve_types_and_reject_duplicates() {
        let value = Value { kind: Some(Kind::Integer(7)) };
        let f = PromptField {
            kind: Field::Choice as i32,
            multiple: true,
            required: true,
            choices: vec![value.clone()],
            ..Default::default()
        };
        assert!(parse(&f, vec![]).is_err());
        assert!(parse(&f, vec!["7".into(), "7".into()]).is_err());
        assert_eq!(parse(&f, vec!["7".into()]).unwrap().unwrap().kind, Some(Kind::List(ValueList { values: vec![value] })));
    }
    #[test]
    fn exact_bounds_and_omitted_optional_answers() {
        let mut f = PromptField {
            kind: Field::Integer as i32,
            ..Default::default()
        };
        f.validation.get_or_insert_default().minimum = Some(Value {
            kind: Some(Kind::Integer(9007199254740993)),
        });
        assert!(parse(&f, vec!["9007199254740992".into()]).is_err());
        assert_eq!(parse(&f, vec![String::new()]), Ok(None));
        f.kind = Field::Float as i32;
        assert!(parse(&f, vec!["1e400".into()]).is_err());
    }
}
