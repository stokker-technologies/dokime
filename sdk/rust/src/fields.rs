/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// A Declared Field as Documents and Statistics Read It

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    fmt,
    marker::PhantomData,
    ops::{Add, Deref, Div, Mul, Sub},
};

// Third Party Imports

// Local Imports
use crate::documents::Trace;
use crate::{DataExpression, Error, Result, Statistics, Value, value};

/* === Constants === */

/* === Macros === */

macro_rules! arithmetic {
    ($($trait:ident $method:ident),+) => {$(
        impl<T, Right: Into<DataExpression>> $trait<Right> for FieldExpression<T> {
            type Output = DataExpression;
            fn $method(self, right: Right) -> DataExpression {
                self.expression.$method(right)
            }
        }
        impl<T> $trait<FieldExpression<T>> for f64 {
            type Output = DataExpression;
            fn $method(self, right: FieldExpression<T>) -> DataExpression {
                self.$method(right.expression)
            }
        }
    )+};
}

macro_rules! numeric {
    ($($number:ty => $sum:ty, $read:expr, $total:expr;)+) => {$(
        impl Numeric for $number {
            type Sum = $sum;
            fn read(value: &Value) -> Option<Self> {
                $read(value)
            }
            fn total(value: &Value) -> Option<$sum> {
                $total(value)
            }
        }
    )+};
}

/* === Type Aliases === */

/* === Structs === */

/// One field a stream or record declares, as `Rail::voltage()` names it; `T` is the type of its values. It is a
/// [`DataExpression`] wherever a document reads one, and anything computed from it is a plain expression.
pub struct FieldExpression<T> {
    expression: DataExpression,
    marker: PhantomData<fn() -> T>,
}

/// One field's values summarized. What the field itself holds keeps its type, so a whole number stays exact at any size.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldStatistics<T: Numeric> {
    pub count: u64,
    pub min: T,
    pub max: T,
    pub first: T,
    pub last: T,
    pub sum: T::Sum,
    pub mean: f64,
    pub stddev: f64,
    /// Exact when a step is named; over a whole run that is still open, an estimate within one histogram bin, as are the
    /// percentiles.
    pub median: f64,
    /// Exact or estimated as the median is.
    pub p05: f64,
    pub p95: f64,
    pub p99: f64,
}

/* === Enums === */

/* === Traits === */

/// The number types a stream field can hold.
pub trait Numeric: Copy + fmt::Debug + PartialEq {
    /// Wide enough for the total of any stream: `i128` for whole numbers, `f64` otherwise.
    type Sum: Copy + fmt::Debug + PartialEq;
    #[doc(hidden)]
    fn read(value: &Value) -> Option<Self>;
    #[doc(hidden)]
    fn total(value: &Value) -> Option<Self::Sum>;
}

/* === Implementations === */

arithmetic!(Add add, Sub sub, Mul mul, Div div);

numeric! {
    f64 => f64, real, real;
    f32 => f64, |value| real(value).map(|number| number as f32), real;
    i32 => i128, |value| whole(value)?.try_into().ok(), whole;
    i64 => i128, |value| whole(value)?.try_into().ok(), whole;
    u32 => i128, |value| whole(value)?.try_into().ok(), whole;
    u64 => i128, |value| whole(value)?.try_into().ok(), whole;
}

impl<T> FieldExpression<T> {
    pub(crate) fn new(expression: DataExpression) -> Self {
        Self { expression, marker: PhantomData }
    }
}

impl<T> Clone for FieldExpression<T> {
    fn clone(&self) -> Self {
        Self::new(self.expression.clone())
    }
}

impl<T> fmt::Debug for FieldExpression<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.expression.fmt(formatter)
    }
}

impl<T> Deref for FieldExpression<T> {
    type Target = DataExpression;
    fn deref(&self) -> &DataExpression {
        &self.expression
    }
}

impl<T> From<FieldExpression<T>> for DataExpression {
    fn from(field: FieldExpression<T>) -> Self {
        field.expression
    }
}

impl<T> From<FieldExpression<T>> for Trace {
    fn from(field: FieldExpression<T>) -> Self {
        field.expression.into()
    }
}

impl<T: Numeric> FieldStatistics<T> {
    pub(crate) fn of(statistics: &Statistics) -> Result<Self> {
        fn member<N>(value: &Option<Value>, read: fn(&Value) -> Option<N>) -> Result<N> {
            value.as_ref().and_then(read).ok_or_else(|| Error::Invalid("Read Statistics: Missing Payload".into()))
        }
        Ok(Self {
            count: statistics.count,
            min: member(&statistics.min, T::read)?,
            max: member(&statistics.max, T::read)?,
            first: member(&statistics.first, T::read)?,
            last: member(&statistics.last, T::read)?,
            sum: member(&statistics.sum, T::total)?,
            mean: member(&statistics.mean, real)?,
            stddev: statistics.stddev,
            median: member(&statistics.median, real)?,
            p05: member(&statistics.p05, real)?,
            p95: member(&statistics.p95, real)?,
            p99: member(&statistics.p99, real)?,
        })
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn whole(value: &Value) -> Option<i128> {
    match value.kind.as_ref()? {
        value::Kind::Integer(number) => Some((*number).into()),
        value::Kind::UnsignedInteger(number) => Some((*number).into()),
        // A Total Past 64 Bits Travels as a Fraction Over One.
        value::Kind::Exact(number) if number.denominator == "1" => {
            let magnitude = number.numerator.parse::<i128>().ok()?;
            Some(if number.negative { -magnitude } else { magnitude })
        }
        _ => None,
    }
}

fn real(value: &Value) -> Option<f64> {
    match value.kind.as_ref()? {
        value::Kind::Number(number) => Some(*number),
        value::Kind::Integer(number) => Some(*number as f64),
        value::Kind::UnsignedInteger(number) => Some(*number as f64),
        value::Kind::Exact(number) => {
            let magnitude = number.numerator.parse::<u128>().ok()? as f64 / number.denominator.parse::<u128>().ok()? as f64;
            Some(if number.negative { -magnitude } else { magnitude })
        }
        _ => None,
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::FieldStatistics;
    use crate::{ExactNumber, Statistics, Value, value};

    #[test]
    fn whole_numbers_stay_exact_past_what_a_float_or_their_own_type_holds() {
        let kind = |kind| Some(Value { kind: Some(kind) });
        let exact = |numerator: u128, denominator: &str| {
            kind(value::Kind::Exact(ExactNumber {
                negative: false,
                numerator: numerator.to_string(),
                denominator: denominator.into(),
            }))
        };
        let (low, high, rank) =
            (kind(value::Kind::Integer(1)), kind(value::Kind::UnsignedInteger(u64::MAX)), kind(value::Kind::Number(2.0)));
        let read = Statistics {
            count: 2,
            min: low.clone(),
            max: high.clone(),
            first: low,
            last: high,
            sum: exact(1 << 64, "1"),
            mean: exact(7, "2"),
            median: rank.clone(),
            p05: rank.clone(),
            p95: rank.clone(),
            p99: rank,
            ..Default::default()
        };
        let energy = FieldStatistics::<u64>::of(&read).unwrap();
        assert_eq!((energy.min, energy.max, energy.sum, energy.mean), (1, u64::MAX, 1 << 64, 3.5));
        // A Field Declared Narrower Than Its Values Is Refused, Never Rounded.
        assert!(FieldStatistics::<u32>::of(&read).is_err());
    }
}
