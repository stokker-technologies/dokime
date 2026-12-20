// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Editing a plot's traces: retarget a trace to another field, colour it by one, add the next
//! unplotted choice, and compare a viewer's traces with the document's. Every edited trace stays
//! named by the field it plots, so no placeholder trace can exist.

use dokime_protocol::model::{DataExpression, PlotKind, Trace, data_expression::Kind};

/// The stream or record field an expression plots, through any aggregate, transform or arithmetic.
pub fn field(e: &DataExpression) -> Option<&str> {
    match e.kind.as_ref()? {
        Kind::Stream(r) | Kind::Record(r) => Some(&r.field),
        Kind::Transform(t) => field(t.input.as_ref()?),
        Kind::Aggregate(a) => field(a.input.as_ref()?),
        Kind::Arithmetic(a) => a.left.as_deref().and_then(field).or_else(|| a.right.as_deref().and_then(field)),
        _ => None,
    }
}

/// `e` reading `to` instead of its field, keeping its aggregate, transforms and arithmetic; the
/// label is cleared so the trace is named by its new field.
pub fn retargeted(e: &DataExpression, to: &str) -> DataExpression {
    let mut e = e.clone();
    e.label.clear();
    match e.kind.as_mut() {
        Some(Kind::Stream(r) | Kind::Record(r)) => r.field = to.to_owned(),
        Some(Kind::Transform(t)) => t.input = t.input.as_deref().map(|i| Box::new(retargeted(i, to))),
        Some(Kind::Aggregate(a)) => a.input = a.input.as_deref().map(|i| Box::new(retargeted(i, to))),
        Some(Kind::Arithmetic(a)) => {
            a.left = a.left.as_deref().map(|i| Box::new(retargeted(i, to)));
            a.right = a.right.as_deref().map(|i| Box::new(retargeted(i, to)));
        }
        _ => {}
    }
    e
}

/// `field` of the stream or record `trace` plots, for colouring it; `None` when it reads neither.
fn sibling(trace: &Trace, to: &str) -> Option<DataExpression> {
    let mut source = trace.y.as_ref()?;
    loop {
        source = match source.kind.as_ref()? {
            Kind::Stream(_) | Kind::Record(_) => break,
            Kind::Transform(t) => t.input.as_deref()?,
            Kind::Aggregate(a) => a.input.as_deref()?,
            Kind::Arithmetic(a) => a.left.as_deref().or(a.right.as_deref())?,
            _ => return None,
        };
    }
    Some(retargeted(source, to))
}

/// `trace` coloured by `to` of its own stream or record, or uncoloured for `None`.
pub fn recolored(trace: &Trace, to: Option<&str>) -> Trace {
    Trace {
        color: to.and_then(|to| sibling(trace, to)),
        ..trace.clone()
    }
}

/// A copy of the last trace on the first choice no trace plots yet, or `None` when every choice is
/// already shown.
pub fn added(traces: &[Trace], choices: &[DataExpression]) -> Option<Trace> {
    let shown: Vec<_> = traces.iter().filter_map(|t| t.y.as_ref().and_then(field)).collect();
    let choice = choices.iter().find(|c| field(c).is_some_and(|f| !shown.contains(&f)))?;
    let to = field(choice)?;
    Some(match traces.last() {
        Some(last) => Trace {
            y: last.y.as_ref().map(|y| retargeted(y, to)),
            color: None,
            ..last.clone()
        },
        None => Trace {
            y: Some(choice.clone()),
            ..Default::default()
        },
    })
}

/// Whether two trace lists plot the same fields on the same axes with the same colouring.
pub fn same(left: &[Trace], right: &[Trace]) -> bool {
    let key = |t: &Trace| {
        (t.axis, t.y.as_ref().and_then(field).map(str::to_owned), t.color.as_ref().and_then(field).map(str::to_owned), t.color_scale)
    };
    left.len() == right.len() && left.iter().zip(right).all(|(l, r)| key(l) == key(r))
}

/// What a plot kind lets a viewer change per trace: its y axis, its colouring.
pub fn editable(kind: PlotKind) -> (bool, bool) {
    (kind == PlotKind::TimeSeries, matches!(kind, PlotKind::Xy | PlotKind::Trajectory))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dokime_protocol::model::{AggregateExpression, FieldReference};

    fn stream(field: &str) -> DataExpression {
        DataExpression {
            label: String::new(),
            kind: Some(Kind::Stream(FieldReference {
                identifier: "psu".into(),
                field: field.into(),
            })),
        }
    }

    #[test]
    fn retargeting_keeps_the_aggregate_and_drops_the_label() {
        let mean = DataExpression {
            label: "Mean Voltage".into(),
            kind: Some(Kind::Aggregate(Box::new(AggregateExpression {
                input: Some(Box::new(stream("voltage"))),
                ..Default::default()
            }))),
        };
        let current = retargeted(&mean, "current");
        assert_eq!(field(&current), Some("current"));
        assert!(current.label.is_empty());
        assert!(matches!(current.kind, Some(Kind::Aggregate(_))));
    }

    #[test]
    fn adding_takes_the_first_unplotted_choice() {
        let choices = [stream("voltage"), stream("current"), stream("power")];
        let traces = vec![Trace {
            y: Some(stream("voltage")),
            axis: 1,
            ..Default::default()
        }];
        let next = added(&traces, &choices).unwrap();
        assert_eq!(next.y.as_ref().and_then(field), Some("current"));
        assert_eq!(next.axis, 1, "a new trace copies the last one's axis");
        let all: Vec<_> = choices.iter().map(|c| Trace { y: Some(c.clone()), ..Default::default() }).collect();
        assert!(added(&all, &choices).is_none());
    }

    #[test]
    fn colouring_reads_the_same_stream() {
        let trace = Trace {
            y: Some(stream("x")),
            ..Default::default()
        };
        let coloured = recolored(&trace, Some("temperature"));
        assert_eq!(coloured.color.as_ref().and_then(field), Some("temperature"));
        assert!(recolored(&coloured, None).color.is_none());
        assert!(!same(&[trace.clone()], &[coloured]));
        assert!(same(&[trace.clone()], &[trace]));
    }
}
