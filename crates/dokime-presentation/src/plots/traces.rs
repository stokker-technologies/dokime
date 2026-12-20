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

use dokime_protocol::model::{DataExpression, ExpressionSource, FieldReference, PlotKind, Trace, data_expression::Kind};

fn source(e: &DataExpression) -> Option<(ExpressionSource<'_>, &str)> {
    match e.kind.as_ref()? {
        Kind::Stream(r) => Some((ExpressionSource::Stream(&r.identifier), &r.field)),
        Kind::Record(r) => Some((ExpressionSource::Record(&r.identifier), &r.field)),
        _ => e.operands().find_map(source),
    }
}

/// The stream or record field an expression plots, through any aggregate, transform or arithmetic.
pub fn field(e: &DataExpression) -> Option<&str> {
    source(e).map(|(_, field)| field)
}

/// `e` reading `to` instead of its field, keeping its aggregate, transforms and arithmetic; the
/// label is cleared so the trace is named by its new field.
pub fn retargeted(e: &DataExpression, to: &str) -> DataExpression {
    fn replace(e: &mut DataExpression, to: &str) -> Option<()> {
        match e.kind.as_mut()? {
            Kind::Stream(r) | Kind::Record(r) => r.field = to.to_owned(),
            Kind::Transform(t) => replace(t.input.as_mut()?, to)?,
            Kind::Aggregate(a) => replace(a.input.as_mut()?, to)?,
            Kind::Arithmetic(a) => a.left.as_mut().and_then(|l| replace(l, to)).or_else(|| replace(a.right.as_mut()?, to))?,
            _ => return None,
        }
        e.label.clear();
        Some(())
    }
    let mut e = e.clone();
    replace(&mut e, to);
    e
}

fn sibling(source: ExpressionSource<'_>, to: &str) -> DataExpression {
    let reference = |id: &str| FieldReference { identifier: id.into(), field: to.into() };
    let kind = match source {
        ExpressionSource::Stream(id) => Kind::Stream(reference(id)),
        ExpressionSource::Record(id) => Kind::Record(reference(id)),
    };
    DataExpression { kind: Some(kind), ..Default::default() }
}

/// `trace` coloured by `to` of its own stream or record, or uncoloured for `None`.
pub fn recolored(trace: &Trace, to: Option<&str>) -> Trace {
    Trace {
        color: to.and_then(|to| source(trace.y.as_ref()?).map(|(s, _)| sibling(s, to))),
        ..trace.clone()
    }
}

/// The first unplotted choice, copying the last trace from the same source.
pub fn added(traces: &[Trace], choices: &[DataExpression]) -> Option<Trace> {
    let shown: Vec<_> = traces.iter().filter_map(|t| source(t.y.as_ref()?)).collect();
    let (from, to) = choices.iter().filter_map(source).find(|c| !shown.contains(c))?;
    Some(match traces.iter().rfind(|t| t.y.as_ref().and_then(source).is_some_and(|(s, _)| s == from)) {
        Some(last) => Trace {
            y: last.y.as_ref().map(|y| retargeted(y, to)),
            color: None,
            ..last.clone()
        },
        None => Trace {
            y: Some(sibling(from, to)),
            ..Default::default()
        },
    })
}

/// Whether the viewer's traces still match the document's.
pub fn same(left: &[Trace], right: &[Trace]) -> bool {
    left == right
}

/// What a plot kind lets a viewer change per trace: its y axis, its colouring.
pub fn editable(kind: PlotKind) -> (bool, bool) {
    (kind == PlotKind::TimeSeries, matches!(kind, PlotKind::Xy | PlotKind::Trajectory))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dokime_protocol::model::AggregateExpression;

    fn stream(field: &str) -> DataExpression {
        FieldReference::new("psu").field(field)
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
    fn retargeting_changes_only_the_first_field() {
        let reference = stream("reference_voltage").label("Reference");
        let delta = stream("voltage") - reference.clone();
        assert_eq!(retargeted(&delta, "current"), stream("current") - reference);
        assert_eq!(retargeted(&(2.0 * stream("voltage")), "current"), 2.0 * stream("current"));
    }

    #[test]
    fn choice_labels_stay_out_of_traces() {
        let trace = added(&[], &[stream("voltage").label("Voltage")]).unwrap();
        let document = Trace {
            y: Some(stream("voltage")),
            ..Default::default()
        };
        assert_eq!(trace.y.as_ref().and_then(crate::plots::trace_key), Some("voltage"));
        assert_eq!(trace.y, document.y);
        assert!(same(&[trace], &[document]));
    }

    #[test]
    fn adding_uses_the_choices_source() {
        let traces = [
            Trace {
                y: Some(stream("voltage")),
                ..Default::default()
            },
            Trace {
                y: Some(FieldReference::new("meter").field("power")),
                ..Default::default()
            },
        ];
        for field in ["current", "power"] {
            let next = added(&traces, &[stream(field)]).unwrap();
            assert_eq!(next.y, Some(stream(field)));
        }
    }

    #[test]
    fn reset_compares_the_whole_expression() {
        let trace = |y| Trace { y: Some(y), ..Default::default() };
        let original = [trace(stream("voltage"))];
        assert!(same(&original, &original.clone()));
        for changed in [
            FieldReference::new("meter").field("voltage"),
            stream("voltage") * 2.0,
            stream("voltage").per_case(),
            stream("voltage").label("V"),
        ] {
            assert!(!same(&original, &[trace(changed)]));
        }
    }

    #[test]
    fn colouring_finds_a_field_after_a_literal() {
        let trace = Trace {
            y: Some(2.0 * stream("voltage").per_case()),
            ..Default::default()
        };
        assert_eq!(recolored(&trace, Some("temperature")).color, Some(stream("temperature")));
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
        assert!(!same(std::slice::from_ref(&trace), &[coloured]));
        assert!(same(std::slice::from_ref(&trace), std::slice::from_ref(&trace)));
    }
}
