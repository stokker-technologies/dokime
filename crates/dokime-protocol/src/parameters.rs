/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Parameter Values
//
// Each kind of parameter is a plain struct; compose it with `..Number::new(id, label)` and convert it into the
// canonical parameter message with `From`.

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::model::{
    self, Metadata, ParameterExpansion, ParameterExpression, ParameterExpressions, Value, ValueList, ValueType, parameter_expansion,
    parameter_expression, value,
};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// A real-valued parameter with optional inclusive bounds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Number {
    pub id: String,
    pub label: String,
    pub unit: String,
    pub default: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

/// An exact unsigned integer parameter.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Count {
    pub id: String,
    pub label: String,
    pub unit: String,
    pub default: Option<u64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

/// An Input File With an Optional Project Asset.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub id: String,
    pub label: String,
    pub default: Option<String>,
    pub required: bool,
    pub media_types: Vec<String>,
}

/// A boolean parameter.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flag {
    pub id: String,
    pub label: String,
    pub default: Option<bool>,
}

/// A number swept over its values, one case per value.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sweep {
    pub id: String,
    pub label: String,
    pub unit: String,
    pub values: Vec<f64>,
}

/// One case's ordered list of numbers, with optional inclusive item bounds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Numbers {
    pub id: String,
    pub label: String,
    pub unit: String,
    pub values: Vec<f64>,
    pub min_items: Option<u32>,
    pub max_items: Option<u32>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

macro_rules! named {
    ($($name:ident),+) => {$(
        impl $name {
            pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
                Self { id: id.into(), label: label.into(), ..Self::default() }
            }
        }
    )+};
}

named!(Number, Count, Flag, Sweep, Numbers, File);

impl Default for File {
    fn default() -> Self {
        Self {
            id: String::new(),
            label: String::new(),
            default: None,
            required: true,
            media_types: Vec::new(),
        }
    }
}

impl From<File> for model::Parameter {
    fn from(file: File) -> Self {
        Self {
            required: file.required,
            media_types: file.media_types,
            // The SDK Resolves the Project Path Before Publishing the Suite.
            expression: file.default.map(|name| literal(value::Kind::File(model::FileValue { name, ..Default::default() }))),
            ..parameter(file.id, file.label, ValueType::File)
        }
    }
}

impl From<Number> for model::Parameter {
    fn from(number: Number) -> Self {
        Self {
            unit: number.unit,
            expression: number.default.map(|value| literal(value::Kind::Number(value))),
            min: number.min,
            max: number.max,
            ..parameter(number.id, number.label, ValueType::Number)
        }
    }
}

impl From<Count> for model::Parameter {
    fn from(count: Count) -> Self {
        Self {
            unit: count.unit,
            expression: count.default.map(|value| literal(value::Kind::UnsignedInteger(value))),
            min: count.min,
            max: count.max,
            ..parameter(count.id, count.label, ValueType::UnsignedInteger)
        }
    }
}

impl From<Flag> for model::Parameter {
    fn from(flag: Flag) -> Self {
        Self {
            expression: flag.default.map(|value| literal(value::Kind::Boolean(value))),
            ..parameter(flag.id, flag.label, ValueType::Boolean)
        }
    }
}

impl From<Sweep> for model::Parameter {
    fn from(sweep: Sweep) -> Self {
        Self {
            unit: sweep.unit,
            expression: Some(ParameterExpression {
                kind: Some(parameter_expression::Kind::Array(ParameterExpressions {
                    values: sweep.values.into_iter().map(|number| literal(value::Kind::Number(number))).collect(),
                })),
            }),
            expansion: Some(ParameterExpansion {
                kind: Some(parameter_expansion::Kind::Cartesian(true)),
            }),
            ..parameter(sweep.id, sweep.label, ValueType::Number)
        }
    }
}

impl From<Numbers> for model::Parameter {
    fn from(numbers: Numbers) -> Self {
        Self {
            unit: numbers.unit,
            element_type: ValueType::Number as i32,
            expression: Some(literal(value::Kind::List(ValueList {
                values: numbers.values.into_iter().map(|number| Value { kind: Some(value::Kind::Number(number)) }).collect(),
            }))),
            min_items: numbers.min_items,
            max_items: numbers.max_items,
            ..parameter(numbers.id, numbers.label, ValueType::List)
        }
    }
}

impl From<f64> for value::Kind {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl From<u64> for value::Kind {
    fn from(value: u64) -> Self {
        Self::UnsignedInteger(value)
    }
}

impl From<bool> for value::Kind {
    fn from(value: bool) -> Self {
        Self::Boolean(value)
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn parameter(id: String, label: String, kind: ValueType) -> model::Parameter {
    model::Parameter {
        metadata: Some(Metadata::new(id, label)),
        r#type: kind as i32,
        ..Default::default()
    }
}

fn literal(kind: value::Kind) -> ParameterExpression {
    ParameterExpression {
        kind: Some(parameter_expression::Kind::Literal(Value { kind: Some(kind) })),
    }
}

/* === Tests === */
