/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Expressions

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    ops::{Add, Div, Mul, Sub},
    time::Duration,
};

// Third Party Imports

// Local Imports
use crate::model::{
    Aggregate, AggregateExpression, ArithmeticExpression, ArithmeticOperator, AtExpression, DataExpression, DocumentFilter, ExactNumber,
    FieldReference, FilterOperator, TransformExpression, Value, data_expression, transform_expression, value,
};

/* === Constants === */

/* === Macros === */

/// Arithmetic Operators Over Expressions, With a Number on Either Side.
macro_rules! arithmetic {
    ($trait:ident, $method:ident, $operator:ident) => {
        impl<Right: Into<DataExpression>> $trait<Right> for DataExpression {
            type Output = DataExpression;
            fn $method(self, right: Right) -> DataExpression {
                self.arithmetic(ArithmeticOperator::$operator, right.into())
            }
        }
        impl $trait<DataExpression> for f64 {
            type Output = DataExpression;
            fn $method(self, right: DataExpression) -> DataExpression {
                DataExpression::from(self).arithmetic(ArithmeticOperator::$operator, right)
            }
        }
    };
}

/// Plain Values Written Straight Into a Filter.
macro_rules! values {
    ($($source:ty => $kind:ident),+ $(,)?) => {$(
        impl From<$source> for value::Kind {
            fn from(value: $source) -> Self {
                Self::$kind(value.into())
            }
        }
        impl From<$source> for Value {
            fn from(value: $source) -> Self {
                Self { kind: Some(value.into()) }
            }
        }
    )+};
}

/* === Type Aliases === */

/* === Structs === */

/// The record a value is read at or a marker is drawn from: one an SDK declares, or a name decided at run time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordName(pub String);

/* === Enums === */

/// One Source an Expression Reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ExpressionSource<'a> {
    Stream(&'a str),
    Record(&'a str),
}

/* === Traits === */

/* === Implementations === */

impl FieldReference {
    pub fn new(identifier: impl Into<String>) -> Self {
        Self {
            identifier: identifier.into(),
            field: String::new(),
        }
    }

    pub fn field(&self, field: impl Into<String>) -> DataExpression {
        let reference = Self {
            identifier: self.identifier.clone(),
            field: field.into(),
        };
        DataExpression {
            label: String::new(),
            kind: Some(data_expression::Kind::Stream(reference)),
        }
    }

    /// The Same Reference Reading a Record Type's Field.
    pub fn record(&self, field: impl Into<String>) -> DataExpression {
        let reference = Self {
            identifier: self.identifier.clone(),
            field: field.into(),
        };
        DataExpression {
            label: String::new(),
            kind: Some(data_expression::Kind::Record(reference)),
        }
    }
}

impl DataExpression {
    pub fn label(&self, label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            kind: self.kind.clone(),
        }
    }

    pub fn detail(&self, field: impl Into<String>) -> Self {
        self.transform(transform_expression::Kind::Detail(field.into()))
    }

    pub fn time_between(&self, record: impl Into<RecordName>) -> Self {
        self.transform(transform_expression::Kind::TimeBetween(record.into().0))
    }

    /// The value held when each record was written, as in `Rail::voltage().at(LoadPoint::record(), None)`; a record
    /// whose held value is older than `within` is left out.
    pub fn at(&self, record: impl Into<RecordName>, within: impl Into<Option<Duration>>) -> Self {
        self.transform(transform_expression::Kind::At(AtExpression {
            record_type: record.into().0,
            within_s: within.into().map(|within| within.as_secs_f64()),
        }))
    }

    /// A filter keeping the rows whose value equals this one, as in `LinkChange::event().eq("connected")`.
    pub fn eq(&self, value: impl Into<value::Kind>) -> DocumentFilter {
        self.filter(FilterOperator::Eq, Some(value.into()))
    }

    pub fn ne(&self, value: impl Into<value::Kind>) -> DocumentFilter {
        self.filter(FilterOperator::Ne, Some(value.into()))
    }

    pub fn gt(&self, value: impl Into<value::Kind>) -> DocumentFilter {
        self.filter(FilterOperator::Gt, Some(value.into()))
    }

    pub fn ge(&self, value: impl Into<value::Kind>) -> DocumentFilter {
        self.filter(FilterOperator::Ge, Some(value.into()))
    }

    pub fn lt(&self, value: impl Into<value::Kind>) -> DocumentFilter {
        self.filter(FilterOperator::Lt, Some(value.into()))
    }

    pub fn le(&self, value: impl Into<value::Kind>) -> DocumentFilter {
        self.filter(FilterOperator::Le, Some(value.into()))
    }

    pub fn contains(&self, value: impl Into<value::Kind>) -> DocumentFilter {
        self.filter(FilterOperator::Contains, Some(value.into()))
    }

    pub fn exists(&self) -> DocumentFilter {
        self.filter(FilterOperator::Exists, None)
    }

    fn filter(&self, operator: FilterOperator, value: Option<value::Kind>) -> DocumentFilter {
        DocumentFilter {
            expression: Some(self.clone()),
            operator: operator as i32,
            value: value.map(|kind| Value { kind: Some(kind) }),
        }
    }

    pub fn at_record(&self) -> Option<&AtExpression> {
        match self.kind.as_ref()? {
            data_expression::Kind::Transform(transform) => match transform.kind.as_ref()? {
                transform_expression::Kind::At(at) => Some(at),
                _ => transform.input.as_deref()?.at_record(),
            },
            data_expression::Kind::Aggregate(aggregate) => aggregate.input.as_deref()?.at_record(),
            // A Whole-Run Aggregate Operand Is One Value, so Only a Per-Row Operand Samples the Row.
            data_expression::Kind::Arithmetic(_) => self.per_row_operands().find_map(Self::at_record),
            _ => None,
        }
    }

    /// The Arithmetic Operands Read Row by Row: Every Operand but Whole-Run Aggregates.
    pub fn per_row_operands(&self) -> impl Iterator<Item = &DataExpression> {
        self.operands().filter(|operand| !matches!(operand.kind, Some(data_expression::Kind::Aggregate(_))))
    }

    /// The Expressions This One Is Computed From: a Transform's or Aggregate's Input, or Both Arithmetic Operands.
    pub fn operands(&self) -> impl Iterator<Item = &DataExpression> {
        let (first, second) = match self.kind.as_ref() {
            Some(data_expression::Kind::Transform(transform)) => (transform.input.as_deref(), None),
            Some(data_expression::Kind::Aggregate(aggregate)) => (aggregate.input.as_deref(), None),
            Some(data_expression::Kind::Arithmetic(arithmetic)) => (arithmetic.left.as_deref(), arithmetic.right.as_deref()),
            _ => (None, None),
        };
        first.into_iter().chain(second)
    }

    /// Every Stream and Record Type the Expression Reads, Including Records That Sample or Time It.
    pub fn sources(&self) -> Vec<ExpressionSource<'_>> {
        let mut sources = Vec::new();
        self.collect_sources(&mut sources);
        sources
    }

    fn collect_sources<'a>(&'a self, sources: &mut Vec<ExpressionSource<'a>>) {
        match self.kind.as_ref() {
            Some(data_expression::Kind::Stream(reference)) => sources.push(ExpressionSource::Stream(&reference.identifier)),
            Some(data_expression::Kind::Record(reference)) => sources.push(ExpressionSource::Record(&reference.identifier)),
            Some(data_expression::Kind::Transform(transform)) => match transform.kind.as_ref() {
                Some(transform_expression::Kind::At(at)) => sources.push(ExpressionSource::Record(&at.record_type)),
                Some(transform_expression::Kind::TimeBetween(previous)) => sources.push(ExpressionSource::Record(previous)),
                _ => (),
            },
            _ => (),
        }
        for operand in self.operands() {
            operand.collect_sources(sources);
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        self.validate_at(0)
    }

    fn validate_at(&self, depth: usize) -> Result<(), String> {
        let name = if self.label.is_empty() { "at" } else { &self.label };
        let invalid = |action: &str| format!("Validate Expression '{name}': {action}");
        if depth > 32 {
            return Err(invalid("Reduce Nesting to 32 Levels"));
        }
        match self.kind.as_ref() {
            Some(data_expression::Kind::Transform(transform)) => {
                let input = transform.input.as_deref().ok_or_else(|| invalid("Supply the Transform Input"))?;
                if let Some(transform_expression::Kind::At(at)) = &transform.kind {
                    if !input.is_telemetry() {
                        return Err(invalid("Apply at to a Telemetry Source"));
                    }
                    if at.record_type.is_empty() {
                        return Err(invalid("Name the Record Type for at"));
                    }
                    if at.within_s.is_some_and(|within| !within.is_finite() || within < 0.0) {
                        return Err(invalid("Set within to Zero or More Seconds"));
                    }
                }
                input.validate_at(depth + 1)
            }
            Some(data_expression::Kind::Aggregate(aggregate)) => {
                aggregate.input.as_deref().ok_or_else(|| invalid("Supply the Aggregate Input"))?.validate_at(depth + 1)
            }
            Some(data_expression::Kind::Arithmetic(arithmetic)) => {
                if !matches!(
                    ArithmeticOperator::try_from(arithmetic.operator),
                    Ok(ArithmeticOperator::Add | ArithmeticOperator::Subtract | ArithmeticOperator::Multiply | ArithmeticOperator::Divide)
                ) {
                    return Err(invalid("Select an Arithmetic Operator"));
                }
                let left = arithmetic.left.as_deref().ok_or_else(|| invalid("Supply the Left Operand"))?;
                let right = arithmetic.right.as_deref().ok_or_else(|| invalid("Supply the Right Operand"))?;
                left.validate_at(depth + 1)?;
                right.validate_at(depth + 1)
            }
            _ => Ok(()),
        }
    }

    fn is_telemetry(&self) -> bool {
        match self.kind.as_ref() {
            Some(data_expression::Kind::Stream(_)) => true,
            Some(data_expression::Kind::Transform(transform)) if matches!(transform.kind, Some(transform_expression::Kind::Detail(_))) => {
                transform.input.as_deref().is_some_and(Self::is_telemetry)
            }
            _ => false,
        }
    }

    pub fn per_case(&self) -> Self {
        self.transform(transform_expression::Kind::PerCase(true))
    }

    pub fn aggregate(&self, kind: Aggregate) -> Self {
        self.aggregate_with_percentile(kind, 0.0)
    }

    pub fn percentile(&self, rank: f64) -> Self {
        self.aggregate_with_percentile(Aggregate::Percentile, rank)
    }

    fn aggregate_with_percentile(&self, kind: Aggregate, percentile: f64) -> Self {
        let label = self.label.clone();
        let aggregate = AggregateExpression {
            input: Some(Box::new(self.clone())),
            kind: kind as i32,
            percentile,
        };
        Self {
            label,
            kind: Some(data_expression::Kind::Aggregate(Box::new(aggregate))),
        }
    }

    fn transform(&self, kind: transform_expression::Kind) -> Self {
        let label = self.label.clone();
        let transform = TransformExpression {
            input: Some(Box::new(self.clone())),
            kind: Some(kind),
        };
        Self {
            label,
            kind: Some(data_expression::Kind::Transform(Box::new(transform))),
        }
    }

    pub fn count(&self) -> Self {
        self.aggregate(Aggregate::Count)
    }

    pub fn sum(&self) -> Self {
        self.aggregate(Aggregate::Sum)
    }

    pub fn min(&self) -> Self {
        self.aggregate(Aggregate::Min)
    }

    pub fn max(&self) -> Self {
        self.aggregate(Aggregate::Max)
    }

    pub fn mean(&self) -> Self {
        self.aggregate(Aggregate::Mean)
    }

    pub fn std(&self) -> Self {
        self.aggregate(Aggregate::Stddev)
    }

    pub fn median(&self) -> Self {
        self.aggregate(Aggregate::Median)
    }

    pub fn rms(&self) -> Self {
        self.aggregate(Aggregate::Rms)
    }

    pub fn first(&self) -> Self {
        self.aggregate(Aggregate::First)
    }

    pub fn last(&self) -> Self {
        self.aggregate(Aggregate::Last)
    }

    fn arithmetic(self, operator: ArithmeticOperator, right: DataExpression) -> Self {
        let label = self.label.clone();
        let arithmetic = ArithmeticExpression {
            left: Some(Box::new(self)),
            operator: operator as i32,
            right: Some(Box::new(right)),
        };
        Self {
            label,
            kind: Some(data_expression::Kind::Arithmetic(Box::new(arithmetic))),
        }
    }
}

/// A Number Is a Literal Operand, So `voltage - 12.0` and `voltage - voltage.median()` Read Alike.
impl From<f64> for DataExpression {
    fn from(number: f64) -> Self {
        Self {
            label: String::new(),
            kind: Some(data_expression::Kind::Literal(Value { kind: Some(value::Kind::Number(number)) })),
        }
    }
}

impl From<&str> for RecordName {
    fn from(name: &str) -> Self {
        Self(name.into())
    }
}

impl From<String> for RecordName {
    fn from(name: String) -> Self {
        Self(name)
    }
}

values!(f32 => Number, f64 => Number, i32 => Integer, i64 => Integer, u32 => UnsignedInteger, u64 => UnsignedInteger, bool => Boolean, &str => Text, String => Text);
/// A whole number of any size, such as a stream field's sum; one past 64 bits travels as a fraction over one.
impl From<i128> for Value {
    fn from(value: i128) -> Self {
        if let Ok(value) = i64::try_from(value) {
            return value.into();
        }
        if let Ok(value) = u64::try_from(value) {
            return value.into();
        }
        let exact = ExactNumber {
            negative: value < 0,
            numerator: value.unsigned_abs().to_string(),
            denominator: "1".into(),
        };
        Self { kind: Some(value::Kind::Exact(exact)) }
    }
}
arithmetic!(Add, add, Add);
arithmetic!(Sub, sub, Subtract);
arithmetic!(Mul, mul, Multiply);
arithmetic!(Div, div, Divide);

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;
    use prost::Message;

    #[test]
    fn at_wire_preserves_optional_tolerance_and_owned_operands() {
        let input = FieldReference::new("readings").field("value").label("Distance");
        let sampled = input.clone().at("status", None);
        assert_eq!(sampled.at_record().unwrap().within_s, None);
        let bounded = input.clone().at("status", Duration::from_millis(500));
        let decoded = DataExpression::decode(bounded.encode_to_vec().as_slice()).unwrap();
        assert_eq!(decoded.at_record().unwrap().within_s, Some(0.5));
        assert_eq!(decoded.at_record().unwrap().record_type, "status");
        assert_eq!(decoded.label, "Distance");
        assert_eq!(sampled.at_record().unwrap().within_s, None);
        assert!(input.at_record().is_none());
        assert!(sampled.validate().is_ok());
        assert!(bounded.validate().is_ok());
        for refused in [-0.5, f64::NAN, f64::INFINITY] {
            let at = AtExpression {
                record_type: "status".into(),
                within_s: Some(refused),
            };
            assert!(input.clone().transform(transform_expression::Kind::At(at)).validate().unwrap_err().contains("Zero or More Seconds"));
        }
    }

    #[test]
    fn at_refuses_non_telemetry_sources_and_nested_sampling() {
        let sources = [
            data_expression::Kind::Record(FieldReference::new("status")),
            data_expression::Kind::Parameter("limit".into()),
            data_expression::Kind::Dimension("case".into()),
            data_expression::Kind::Artifact("capture".into()),
        ];
        for source in sources {
            let expression = DataExpression {
                label: "Invalid Sample".into(),
                kind: Some(source),
            }
            .at("status", None);
            let error = expression.validate().unwrap_err();
            assert!(error.contains("Invalid Sample"));
            assert!(error.contains("Telemetry Source"));
        }
        assert!(FieldReference::new("readings").field("value").at("status", None).at("status", None).validate().is_err());
    }

    #[test]
    fn comparisons_build_document_filters() {
        let event = FieldReference::new("link_change").record("event");
        let filter = event.clone().eq("connected");
        assert_eq!(filter.expression, Some(event.clone()));
        assert_eq!(filter.operator, FilterOperator::Eq as i32);
        assert_eq!(filter.value.unwrap().kind, Some(value::Kind::Text("connected".into())));
        assert_eq!(event.clone().ge(3).value.unwrap().kind, Some(value::Kind::Integer(3)));
        assert_eq!(event.exists().value, None);
    }
}
