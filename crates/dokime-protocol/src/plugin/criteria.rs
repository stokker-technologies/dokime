/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Criteria

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::cmp::Ordering;

// Third Party Imports
use num_bigint::BigInt;

// Local Imports
use crate::host::{CriterionVerdict, JudgedCheck};
use crate::model::{CriterionCheck, CriterionChecks, PluginRun, Value, execution, value::Kind};
use crate::plugin::{CriteriaEvaluateRequest, CriteriaEvaluateResponse, criteria_evaluate_response::Answer};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

enum Number {
    /// A Numerator Over a Positive Denominator.
    Exact(BigInt, BigInt),
    /// Not a Number, or an Infinity.
    Special(f64),
}

/* === Traits === */

/* === Implementations === */

impl CriteriaEvaluateRequest {
    /// Validate the execution scope and agreement with the frozen origin.
    pub fn validate_origin(&self) -> Result<&PluginRun, String> {
        execution::validate_call(&self.execution, self.test_case.as_ref(), self.origin.as_ref())
    }
}

impl CriterionCheck {
    /// A value to judge; compose it with its limits and unit, as in
    /// `Check { max: Some(20.0.into()), unit: "mV".into(), ..Check::new("Ripple", ripple) }`.
    pub fn new(label: impl Into<String>, value: impl Into<Value>) -> Self {
        Self {
            label: label.into(),
            value: Some(value.into()),
            ..Default::default()
        }
    }
}

impl From<bool> for Answer {
    fn from(passed: bool) -> Self {
        Self::Passed(passed)
    }
}

impl From<CriterionCheck> for Answer {
    fn from(check: CriterionCheck) -> Self {
        vec![check].into()
    }
}

impl From<Vec<CriterionCheck>> for Answer {
    fn from(checks: Vec<CriterionCheck>) -> Self {
        Self::Checks(CriterionChecks { checks })
    }
}

impl CriteriaEvaluateResponse {
    /// Judge the answer, the one rule every host shares: limits are inclusive, a value that is not a number fails, and
    /// numbers of any kind compare exactly. A check that states nothing to judge is refused.
    pub fn verdict(self) -> Result<CriterionVerdict, String> {
        let checks = match self.answer {
            None => return Err("Answer Pass or Fail, or Return Checks".into()),
            Some(Answer::Passed(passed)) => return Ok(CriterionVerdict { passed, checks: Vec::new() }),
            Some(Answer::Checks(list)) if list.checks.is_empty() => return Err("Return at Least One Check".into()),
            Some(Answer::Checks(list)) => list.checks,
        };
        let checks = checks
            .into_iter()
            .map(|check| {
                let passed = judge(&check).map_err(|reason| format!("Check {}: {reason}", check.label))?;
                Ok(JudgedCheck { check: Some(check), passed })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(CriterionVerdict {
            passed: checks.iter().all(|check| check.passed),
            checks,
        })
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn judge(check: &CriterionCheck) -> Result<bool, &'static str> {
    if check.label.trim().is_empty() {
        return Err("Give It a Label");
    }
    let value = check.value.as_ref().ok_or("Give It a Value")?;
    if let Some(expected) = &check.equals {
        if check.min.is_some() || check.max.is_some() {
            return Err("Use equals, or min and max, Not Both");
        }
        return match (number(value), number(expected)) {
            (Some(value), Some(expected)) => Ok(compare(&value, &expected) == Some(Ordering::Equal)),
            (None, None) if matches!((&value.kind, &expected.kind), (Some(value), Some(expected)) if std::mem::discriminant(value) == std::mem::discriminant(expected)) => {
                Ok(value == expected)
            }
            _ => Err("Compare Values of One Type"),
        };
    }
    let limit = |limit: &Option<Value>| {
        let Some(limit) = limit else { return Ok(None) };
        match number(limit) {
            Some(Number::Special(limit)) if limit.is_nan() => Err("Give a Number as min or max"),
            None => Err("Give a Number as min or max"),
            limit => Ok(limit),
        }
    };
    let (min, max) = (limit(&check.min)?, limit(&check.max)?);
    if min.is_none() && max.is_none() {
        return Err("Give It min, max or equals");
    }
    if matches!((&min, &max), (Some(min), Some(max)) if compare(min, max) == Some(Ordering::Greater)) {
        return Err("Keep min at or Below max");
    }
    let value = number(value).ok_or("Give It a Number to Keep Between min and max")?;
    let above = |min: &Number| matches!(compare(&value, min), Some(Ordering::Greater | Ordering::Equal));
    let below = |max: &Number| matches!(compare(&value, max), Some(Ordering::Less | Ordering::Equal));
    Ok(min.as_ref().is_none_or(above) && max.as_ref().is_none_or(below))
}

fn number(value: &Value) -> Option<Number> {
    Some(match value.kind.as_ref()? {
        Kind::Integer(value) => Number::Exact((*value).into(), 1.into()),
        Kind::UnsignedInteger(value) => Number::Exact((*value).into(), 1.into()),
        Kind::Exact(value) => {
            let numerator = value.numerator.parse::<BigInt>().ok()?;
            Number::Exact(if value.negative { -numerator } else { numerator }, value.denominator.parse().ok()?)
        }
        Kind::Number(value) if !value.is_finite() => Number::Special(*value),
        Kind::Number(value) => {
            // A Float Is a Whole Number of Halvings: Its Mantissa Over a Power of Two.
            let (bits, exponent) = (value.to_bits(), (value.to_bits() >> 52 & 0x7ff) as i32);
            let fraction = bits & ((1 << 52) - 1);
            let mantissa = BigInt::from(if exponent == 0 { fraction << 1 } else { fraction | 1 << 52 });
            let power = exponent - 1075;
            let numerator = if value.is_sign_negative() { -mantissa } else { mantissa } << power.max(0);
            Number::Exact(numerator, BigInt::from(1) << (-power).max(0))
        }
        _ => return None,
    })
}

fn compare(left: &Number, right: &Number) -> Option<Ordering> {
    match (left, right) {
        (Number::Exact(a, b), Number::Exact(c, d)) => Some((a * d).cmp(&(c * b))),
        // Any Finite Number Lies Between the Infinities.
        (Number::Special(left), Number::Special(right)) => left.partial_cmp(right),
        (Number::Special(left), _) => left.partial_cmp(&0.0),
        (_, Number::Special(right)) => 0.0.partial_cmp(right),
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(check: CriterionCheck) -> Result<bool, String> {
        let answer = Answer::from(CriterionCheck { label: "Ripple".into(), ..check });
        CriteriaEvaluateResponse { answer: Some(answer) }.verdict().map(|verdict| verdict.passed)
    }
    fn within(min: Option<Value>, value: impl Into<Value>, max: Option<Value>) -> Result<bool, String> {
        verdict(CriterionCheck {
            value: Some(value.into()),
            min,
            max,
            ..Default::default()
        })
    }
    fn equal(value: impl Into<Value>, equals: impl Into<Value>) -> Result<bool, String> {
        verdict(CriterionCheck {
            value: Some(value.into()),
            equals: Some(equals.into()),
            ..Default::default()
        })
    }

    #[test]
    fn numbers_of_every_kind_compare_exactly_within_inclusive_limits() {
        assert_eq!(within(Some(5.into()), 5.0, Some(5.0.into())), Ok(true));
        assert_eq!(within(None, 20.000_000_1, Some(20.into())), Ok(false));
        // A Float Cannot Hold 2^53 + 1, nor the Largest Counter; Neither Is Rounded to Meet Its Limit.
        assert_eq!(within(None, (1_i64 << 53) + 1, Some(((1_u64 << 53) as f64).into())), Ok(false));
        assert_eq!(within(None, u64::MAX, Some((u64::MAX as f64).into())), Ok(true));
        assert_eq!(equal(u64::MAX, u64::MAX as f64), Ok(false));
        assert_eq!(within(Some((-1).into()), -(1_i128 << 70), None), Ok(false));
        assert_eq!(equal(1_i128 << 70, (1_i128 << 70) as f64), Ok(true));
        assert_eq!(within(Some(5e-324.into()), 0.0, None), Ok(false));
        // Only Not a Number Fails Every Limit.
        assert_eq!(within(Some(f64::NEG_INFINITY.into()), 7, Some(f64::INFINITY.into())), Ok(true));
        assert_eq!(within(Some(f64::NEG_INFINITY.into()), f64::NAN, None), Ok(false));
        assert_eq!((equal("1.4.2", "1.4.2"), equal(true, false)), (Ok(true), Ok(false)));
    }

    #[test]
    fn a_check_without_anything_to_judge_is_refused() {
        let refused = |reason: &str| Err(format!("Check Ripple: {reason}"));
        assert_eq!(within(None, 1, None), refused("Give It min, max or equals"));
        assert_eq!(within(Some(2.into()), 1, Some(1.into())), refused("Keep min at or Below max"));
        assert_eq!(within(Some(f64::NAN.into()), 1, None), refused("Give a Number as min or max"));
        assert_eq!(within(None, "high", Some(1.into())), refused("Give It a Number to Keep Between min and max"));
        assert_eq!(equal("1", 1), refused("Compare Values of One Type"));
        let empty = CriteriaEvaluateResponse { answer: Some(Vec::new().into()) };
        assert_eq!(empty.verdict(), Err("Return at Least One Check".into()));
    }
}
