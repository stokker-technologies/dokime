/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Template Parameters and Their Case Values

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;

// Third Party Imports
use prost_types::Timestamp;

// Local Imports
use crate::wire::model::{Null, ValueList};
use crate::{
    DataExpression, Error, Metadata, Parameter, ParameterExpansion, ParameterExpression, ParameterExpressions, Result, Value, ValueType,
    data_expression, parameter_expansion, parameter_expression, value,
};

/* === Constants === */

/* === Macros === */

/// One Plain Type per Value Kind; a Narrower Integer Refuses a Value It Cannot Hold.
macro_rules! scalars {
    ($($ty:ty => $value:ident as $wide:ty, $named:literal),+ $(,)?) => {$(
        impl ParameterType for $ty {
            const TYPE: ValueType = ValueType::$value;

            fn read(value: Option<&Value>) -> Result<Self> {
                match value.and_then(|value| value.kind.as_ref()) {
                    Some(value::Kind::$value(value)) => {
                        <$ty>::try_from(<$wide>::clone(value)).map_err(|error| Error::Invalid(format!("Supply {}: {error}", $named)))
                    }
                    _ => Err(Error::Invalid(format!("Supply {}", $named))),
                }
            }
            fn write(self) -> Value {
                Value { kind: Some(value::Kind::$value(self.into())) }
            }
        }
    )+};
}

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/// A template's parameters, declared by `#[derive(dokime::Parameters)]`; one value is one case.
///
/// The template lists them as `TemplateParameters::of::<SweepParameters>()`, a step reads its case with
/// `ctx.parameters::<SweepParameters>()`, and `()` stands for no stated value. A document names the value a case gives a
/// parameter as `SweepParameters::nominal()`.
pub trait Parameters: Sized + 'static {
    #[doc(hidden)]
    fn declare() -> Vec<Parameter>;
    #[doc(hidden)]
    fn read(values: &HashMap<String, Value>) -> Result<Self>;
    #[doc(hidden)]
    fn write(self, values: &mut HashMap<String, Value>);
}

/// A type a parameter can have: a plain value, a `Vec` of them, a `File`, or an `Option` of any of these.
pub trait ParameterType: Sized {
    #[doc(hidden)]
    const TYPE: ValueType;
    #[doc(hidden)]
    const ELEMENT: ValueType = ValueType::Unspecified;
    #[doc(hidden)]
    const REQUIRED: bool = true;

    #[doc(hidden)]
    fn read(value: Option<&Value>) -> Result<Self>;
    #[doc(hidden)]
    fn write(self) -> Value;
}

/* === Implementations === */

scalars! {
    bool => Boolean as bool, "a Boolean",
    i32 => Integer as i64, "an Integer",
    i64 => Integer as i64, "an Integer",
    u32 => UnsignedInteger as u64, "an Unsigned Integer",
    u64 => UnsignedInteger as u64, "an Unsigned Integer",
    f64 => Number as f64, "a Number",
    String => Text as String, "a Text",
    Timestamp => Datetime as Timestamp, "a Date and Time",
}

impl<T: ParameterType> ParameterType for Vec<T> {
    const TYPE: ValueType = ValueType::List;
    const ELEMENT: ValueType = T::TYPE;

    fn read(value: Option<&Value>) -> Result<Self> {
        match value.and_then(|value| value.kind.as_ref()) {
            Some(value::Kind::List(list)) => list.values.iter().map(|value| T::read(Some(value))).collect(),
            _ => Err(Error::Invalid("Supply a List".into())),
        }
    }
    fn write(self) -> Value {
        Value {
            kind: Some(value::Kind::List(ValueList {
                values: self.into_iter().map(T::write).collect(),
            })),
        }
    }
}

impl<T: ParameterType> ParameterType for Option<T> {
    const TYPE: ValueType = T::TYPE;
    const ELEMENT: ValueType = T::ELEMENT;
    const REQUIRED: bool = false;

    fn read(value: Option<&Value>) -> Result<Self> {
        match value {
            None | Some(Value { kind: None | Some(value::Kind::Null(_)) }) => Ok(None),
            value => T::read(value).map(Some),
        }
    }
    fn write(self) -> Value {
        self.map_or(Value { kind: Some(value::Kind::Null(Null {})) }, T::write)
    }
}

impl Parameters for () {
    fn declare() -> Vec<Parameter> {
        Vec::new()
    }
    fn read(_: &HashMap<String, Value>) -> Result<Self> {
        Ok(())
    }
    fn write(self, _: &mut HashMap<String, Value>) {}
}

/* === Public Functions === */

/// One Declared Parameter, Before What Its Attributes Add.
pub fn parameter<T: ParameterType>(identifier: &str, label: &str) -> Parameter {
    Parameter {
        metadata: Some(Metadata::new(identifier, label)),
        r#type: T::TYPE as i32,
        element_type: T::ELEMENT as i32,
        required: T::REQUIRED,
        ..Default::default()
    }
}

/// A Parameter as Documents Read It.
pub fn reference(identifier: &str) -> DataExpression {
    DataExpression {
        label: String::new(),
        kind: Some(data_expression::Kind::Parameter(identifier.into())),
    }
}

/// The Value a Case Takes When It States None.
pub fn stated(value: impl ParameterType) -> Option<ParameterExpression> {
    Some(ParameterExpression {
        kind: Some(parameter_expression::Kind::Literal(value.write())),
    })
}

/// Several Values, One Case Each When a Case States None.
pub fn swept<T: ParameterType>(values: Vec<T>) -> Option<ParameterExpression> {
    let values = values.into_iter().filter_map(stated).collect();
    Some(ParameterExpression {
        kind: Some(parameter_expression::Kind::Array(ParameterExpressions { values })),
    })
}

/// Combine Every Swept Value With Those of the Other Sweeps.
pub fn combined() -> Option<ParameterExpansion> {
    Some(ParameterExpansion {
        kind: Some(parameter_expansion::Kind::Cartesian(true)),
    })
}

/// Read One Field of a Case, Naming It When Its Value Does Not Fit.
pub fn read<T: ParameterType>(values: &HashMap<String, Value>, identifier: &str) -> Result<T> {
    T::read(values.get(identifier)).map_err(|error| Error::Invalid(format!("Read Parameter {identifier}: {error}")))
}

/// Refuse a Parameter Stating a Number No Case Can Hold.
pub(crate) fn validate(parameter: &Parameter) -> Result<()> {
    let stated = parameter.expression.iter().all(finite);
    let choices = parameter.choices.iter().all(finite_value);
    let bounds = [parameter.min, parameter.max].into_iter().flatten().all(f64::is_finite);
    if stated && choices && bounds {
        return Ok(());
    }
    let label = parameter.metadata.as_ref().map_or("", |metadata| metadata.label.as_str());
    Err(Error::Invalid(format!("Declare Parameter {label}: Supply Finite Numbers")))
}

/* === Private Functions === */

fn finite(expression: &ParameterExpression) -> bool {
    match &expression.kind {
        Some(parameter_expression::Kind::Literal(value)) => finite_value(value),
        Some(parameter_expression::Kind::Array(array)) => array.values.iter().all(finite),
        _ => true,
    }
}

fn finite_value(value: &Value) -> bool {
    match &value.kind {
        Some(value::Kind::Number(number)) => number.is_finite(),
        Some(value::Kind::List(list)) => list.values.iter().all(finite_value),
        _ => true,
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{ParameterType, Parameters};
    use crate::{ValueType, parameter_expansion, parameter_expression, value};

    #[derive(dokime::Parameters)]
    struct Supply {
        #[dokime(label = "Input Voltage", unit = "V", default = 230.0, min = 0, max = 300)]
        input_voltage: f64,
        #[dokime(label = "Offset", unit = "V", default = -1.5)]
        offset: f64,
    }

    #[derive(dokime::Parameters)]
    struct Sweep {
        #[dokime(flatten)]
        supply: Supply,
        #[dokime(label = "Loads", unit = "A", default = [0.0, 1.0], min_items = 1, max_items = 8)]
        loads: Vec<f64>,
        #[dokime(label = "Nominal", unit = "V", sweep = [12.0, 24.0])]
        nominal: f64,
        #[dokime(label = "Mode", default = "slow", choices = ["slow", "fast"])]
        mode: String,
        #[dokime(label = "Cycles")]
        cycles: Option<u32>,
        #[dokime(label = "Serial Number")]
        serial_number: String,
    }

    #[test]
    fn a_struct_declares_every_parameter_once() {
        let declared = Sweep::declare();
        let names = declared.iter().map(|parameter| parameter.metadata.as_ref().unwrap().identifier.as_str()).collect::<Vec<_>>();
        assert_eq!(names, ["input_voltage", "offset", "loads", "nominal", "mode", "cycles", "serial_number"]);
        let [input, offset, loads, nominal, mode, cycles, serial] = declared.as_slice() else { panic!("Seven Parameters") };
        assert_eq!((input.unit.as_str(), input.min, input.max, input.required), ("V", Some(0.0), Some(300.0), true));
        let literal = |parameter: &crate::Parameter| match parameter.expression.clone().unwrap().kind {
            Some(parameter_expression::Kind::Literal(value)) => value,
            _ => panic!("Literal Default"),
        };
        assert_eq!(literal(offset), (-1.5).write());
        assert_eq!((loads.r#type, loads.element_type), (ValueType::List as i32, ValueType::Number as i32));
        assert_eq!((loads.min_items, loads.max_items), (Some(1), Some(8)));
        assert_eq!(literal(loads), vec![0.0, 1.0].write());
        let Some(parameter_expression::Kind::Array(values)) = &nominal.expression.as_ref().unwrap().kind else { panic!("Sweep") };
        assert_eq!(values.values.len(), 2);
        assert_eq!(nominal.expansion.as_ref().unwrap().kind, Some(parameter_expansion::Kind::Cartesian(true)));
        assert_eq!(mode.choices, [String::from("slow").write(), String::from("fast").write()]);
        assert!(!cycles.required && cycles.expression.is_none());
        assert!(serial.required && serial.expression.is_none());
    }

    #[test]
    fn a_document_names_a_declared_parameter() {
        let named = |expression: crate::DataExpression| expression.kind;
        assert_eq!(named(Sweep::nominal()), Some(crate::data_expression::Kind::Parameter("nominal".into())));
        assert_eq!(named(Supply::offset()), Some(crate::data_expression::Kind::Parameter("offset".into())));
    }

    #[test]
    fn one_value_is_one_case() {
        let mut values = HashMap::new();
        let case = Sweep {
            supply: Supply { offset: 0.5, ..Default::default() },
            loads: vec![2.0],
            nominal: 24.0,
            mode: "fast".into(),
            cycles: None,
            serial_number: "0042".into(),
        };
        case.write(&mut values);
        assert_eq!(values["cycles"].kind, Some(value::Kind::Null(Default::default())));
        let read = Sweep::read(&values).unwrap();
        assert_eq!((read.supply.input_voltage, read.supply.offset, read.loads, read.nominal), (230.0, 0.5, vec![2.0], 24.0));
        assert_eq!((read.mode.as_str(), read.cycles, read.serial_number.as_str()), ("fast", None, "0042"));
        values.insert("nominal".into(), true.write());
        assert_eq!(Sweep::read(&values).err().unwrap().to_string(), "Read Parameter nominal: Supply a Number");
    }
}
