/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Compiled Plot Selections

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

// Third Party Imports
use arrow_array::StructArray;
use arrow_array::TimestampNanosecondArray;
use harmos_query::transform::{FieldPath, FieldPathExecution};

// Local Imports
use crate::{
    Error, ExecutionCut, NumericWindow, Result, Store,
    expressions::{self, Projection},
    scalar::{self, ScalarValue},
};
use dokime_protocol::host::plots::PlotRequest;
use dokime_protocol::model::DataExpression;
use dokime_protocol::model::FieldReference;

use dokime_protocol::model::data_expression;
use dokime_protocol::model::transform_expression;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub struct PlotGroup {
    pub label: String,
    value: ScalarValue,
}
pub struct PlotSelection {
    pub request: PlotRequest,
    pub projected: BTreeSet<String>,
    pub labels: BTreeMap<String, String>,
    /// Projected Keys Naming Another Stream's Field Unchanged, Which a Time Series Reads From That Stream Directly.
    pub direct: BTreeMap<String, FieldReference>,
    /// What Each Projected Key Evaluates.
    pub fields: BTreeMap<String, DataExpression>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    pub fn plot_source_bounds(&self, cut: &ExecutionCut, after: u64, through: u64) -> Result<Option<(i64, i64)>> {
        let plan = self
            .projection
            .lock()
            .map_err(|_| Error::Data("Read Plot Bounds: Restart After the Projection Lock Failed"))?
            .clone()
            .ok_or(Error::Data("Read Plot Bounds: Select the Plot Expressions First"))?;
        let source = plan.source()?;
        let mut bounds = None::<(i64, i64)>;
        if !source.0 {
            let connection = self.reader()?;
            let upper = through.min(i64::MAX as u64) as i64;
            let file = self.stream_file(&connection, &cut.execution.identifier, &source.1)?.unwrap_or(-1);
            let complete: (Option<i64>, Option<i64>) = connection.query_row(
                "SELECT MIN(start_ns),MAX(end_ns) FROM arrow_chunks WHERE file=?1 AND first>?2 AND last<=?3",
                rusqlite::params![file, after as i64, upper],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            bounds = complete.0.zip(complete.1);
            let mut query = connection
                .prepare("SELECT first,last FROM arrow_chunks WHERE file=?1 AND last>?2 AND first<=?3 AND (first<=?2 OR last>?3)")?;
            let partial = query
                .query_map(rusqlite::params![file, after as i64, upper], |row| {
                    Ok((row.get::<_, i64>(0)? as u64, row.get::<_, i64>(1)? as u64))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            drop(query);
            drop(connection);
            for (first, last) in partial {
                self.read_batches(
                    crate::BatchSelection {
                        execution: &cut.execution.identifier,
                        stream: &source.1,
                        after: after.max(first.saturating_sub(1)),
                        through: through.min(last),
                        start_ns: i64::MIN,
                        end_ns: i64::MAX,
                    },
                    &[],
                    |batch| {
                        let storage = batch.column(0).as_any().downcast_ref::<StructArray>().unwrap();
                        let times =
                            storage.column_by_name("source_time").unwrap().as_any().downcast_ref::<TimestampNanosecondArray>().unwrap();
                        for time in times.values() {
                            bounds = Some(bounds.map_or((*time, *time), |(start, end)| (start.min(*time), end.max(*time))));
                        }
                        Ok(true)
                    },
                )?;
            }
            return Ok(bounds);
        }
        self.source_batches(
            cut,
            &source,
            crate::BatchSelection {
                execution: &cut.execution.identifier,
                stream: &source.1,
                after,
                through,
                start_ns: i64::MIN,
                end_ns: i64::MAX,
            },
            &[],
            |batch| {
                let storage = batch.column(0).as_any().downcast_ref::<StructArray>().unwrap();
                let times = storage.column_by_name("source_time").unwrap().as_any().downcast_ref::<TimestampNanosecondArray>().unwrap();
                for time in times.values() {
                    bounds = Some(bounds.map_or((*time, *time), |(start, end)| (start.min(*time), end.max(*time))));
                }
                Ok(true)
            },
        )?;
        Ok(bounds)
    }

    pub fn plot_group_values(&self, window: NumericWindow<'_>, field: &str, maximum: usize) -> Result<Vec<PlotGroup>> {
        let mut groups = Vec::<ScalarValue>::new();
        self.evaluated_batches(window, &[field.into()], |batch| {
            for row in 0..batch.num_rows() {
                let value = FieldPath::from(format!("payload.{field}").as_str()).value(&batch, row)?;
                if matches!(value, ScalarValue::Missing | ScalarValue::Null) {
                    continue;
                }
                if !groups.iter().any(|v| v.compare(&value).is_ok_and(|o| o.is_eq())) {
                    groups.push(value);
                    if groups.len() > maximum {
                        return Err(Error::Declaration("Evaluate Expression: Narrow the Grouped Window or Reduce Its Groups".into()));
                    }
                }
            }
            Ok(true)
        })?;
        groups.sort_by(|a, b| compare_groups(&scalar::text(a), &scalar::text(b)));
        Ok(groups.into_iter().map(|value| PlotGroup { label: scalar::text(&value), value }).collect())
    }
    pub fn select_plot_group(&self, group: Option<&PlotGroup>) -> Result<()> {
        if let Some(plan) = self.projection.lock().map_err(|_| Error::Data("restart after the plot projection lock failed"))?.as_mut() {
            plan.group = group.map(|g| g.value.clone());
        }
        Ok(())
    }
    pub fn plot_selection(&self, cut: &ExecutionCut, request: &PlotRequest) -> Result<PlotSelection> {
        let mut request = request.clone();
        let sampled = request
            .y_expressions
            .iter()
            .chain(request.x_expression.iter())
            .chain(request.z_expression.iter())
            .chain(request.cell_expression.iter())
            .chain(request.facet_expression.iter())
            .any(|expression| expression.at_record().is_some());
        if sampled {
            request.stream.clear();
        } else if request.stream.is_empty() {
            request.stream = request
                .y_expressions
                .iter()
                .chain(request.z_expression.iter())
                .chain(request.x_expression.iter())
                .chain(request.cell_expression.iter())
                .chain(request.facet_expression.iter())
                .filter_map(reference)
                .find(|(_, record)| !record)
                .map(|(reference, _)| reference.identifier.clone())
                .unwrap_or_default();
        }
        let mut selected = request.clone();
        let grouping = request.series_by_expression.clone().or_else(|| {
            request
                .series_by
                .as_ref()
                .filter(|_| !request.stream.is_empty())
                .map(|field| expressions::reference(&request.stream, field, false))
        });
        let mut fields = BTreeMap::new();
        let mut labels = BTreeMap::new();
        let mut projected = BTreeSet::new();
        let mut direct = BTreeMap::new();
        // An Unlabelled Value Reads as the Field It Plots; a Name Another Trace Already Shows Gains Its Source.
        let mut taken = request
            .y_expressions
            .iter()
            .filter_map(|expression| match expression.kind.as_ref() {
                Some(data_expression::Kind::Stream(reference)) if reference.identifier == request.stream => Some(reference.field.clone()),
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        // A Label Names a Field of the Stream Itself Unless Several Traces Reduce That Field.
        let mut own = BTreeMap::<&str, Vec<&str>>::new();
        for expression in &request.y_expressions {
            let input = match expression.kind.as_ref() {
                Some(data_expression::Kind::Aggregate(aggregate)) => aggregate.input.as_deref().and_then(|input| input.kind.as_ref()),
                kind => kind,
            };
            if let Some(data_expression::Kind::Stream(reference)) = input
                && reference.identifier == request.stream
            {
                own.entry(&reference.field).or_default().push(&expression.label);
            }
        }
        labels.extend(own.into_iter().filter_map(|(field, labels)| match labels[..] {
            [label] if !label.is_empty() => Some((field.to_owned(), label.to_owned())),
            _ => None,
        }));
        let grid_bindings = selected.grid.iter_mut().flat_map(|grid| {
            grid.row
                .iter_mut()
                .chain(grid.column.iter_mut())
                .chain(grid.frame.iter_mut())
                .chain(grid.highlights.iter_mut().flat_map(|h| h.row.iter_mut().chain(h.column.iter_mut())))
        });
        for expression in selected
            .y_expressions
            .iter_mut()
            .chain(selected.x_expression.iter_mut())
            .chain(selected.z_expression.iter_mut())
            .chain(selected.cell_expression.iter_mut())
            .chain(selected.facet_expression.iter_mut())
            .chain(selected.series_by_expression.iter_mut())
            .chain(grid_bindings)
        {
            let label = if expression.label.is_empty() {
                fallback_label(expression, &mut taken, fields.len() + 1)
            } else {
                expression.label.clone()
            };
            let input = match expression.kind.as_mut() {
                Some(data_expression::Kind::Aggregate(a)) => {
                    a.input.as_deref_mut().ok_or(Error::Declaration("Evaluate Expression: Supply the Plot Aggregate Input".into()))?
                }
                _ => expression,
            };
            if matches!(input.kind.as_ref(),Some(data_expression::Kind::Stream(r)) if r.identifier==request.stream) {
                continue;
            }
            let key = format!("__dokime_expression_{}", fields.len());
            if let Some(data_expression::Kind::Stream(reference)) = input.kind.as_ref()
                && !sampled
            {
                direct.insert(key.clone(), reference.clone());
            }
            fields.insert(key.clone(), input.clone());
            projected.insert(key.clone());
            labels.insert(key.clone(), label);
            *input = expressions::reference(&request.stream, &key, false);
        }
        if let Some(stream) = &selected.z_stream
            && stream != &request.stream
        {
            let key = format!("__dokime_expression_{}", fields.len());
            fields.insert(key.clone(), expressions::reference(stream, selected.z_field.as_deref().unwrap_or_default(), false));
            projected.insert(key.clone());
            selected.z_stream = Some(request.stream.clone());
            selected.z_field = Some(key);
        }
        let projection = Projection {
            cut: cut.clone(),
            stream: request.stream.clone(),
            fields: fields.clone(),
            filters: request.filters.clone(),
            grouping,
            group: None,
        };
        projection.source()?;
        *self.projection.lock().map_err(|_| Error::Data("restart after the plot projection lock failed"))? = Some(projection);
        selected.filters.clear();
        Ok(PlotSelection {
            request: selected,
            projected,
            labels,
            direct,
            fields,
        })
    }
}

/* === Public Functions === */

/* === Private Functions === */

pub(crate) fn compare_groups(left: &str, right: &str) -> Ordering {
    let number = |value: &str| value.parse::<f64>().ok().filter(|value| value.is_finite());
    match (number(left), number(right)) {
        (Some(a), Some(b)) => a.total_cmp(&b).then_with(|| left.cmp(right)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        _ => left.cmp(right),
    }
}
/// The name of the field `expression` plots, qualified by its source when another value already reads that way.
fn fallback_label(expression: &DataExpression, taken: &mut BTreeSet<String>, ordinal: usize) -> String {
    let named = labelled_source(expression).map(|reference| {
        let field = if reference.field.is_empty() { reference.identifier.clone() } else { reference.field.clone() };
        (format!("{} {field}", reference.identifier), field)
    });
    let (qualified, field) = named.unwrap_or_else(|| ("constant".to_owned(), "constant".to_owned()));
    let label = [field.clone(), qualified].into_iter().find(|label| !taken.contains(label)).unwrap_or_else(|| format!("{field} {ordinal}"));
    taken.insert(label.clone());
    label
}

/// The stream or record field an expression reads through every aggregate and transform, sampling included.
fn labelled_source(expression: &DataExpression) -> Option<&FieldReference> {
    match expression.kind.as_ref()? {
        data_expression::Kind::Stream(reference) | data_expression::Kind::Record(reference) => Some(reference),
        data_expression::Kind::Aggregate(aggregate) => labelled_source(aggregate.input.as_deref()?),
        data_expression::Kind::Transform(transform) => labelled_source(transform.input.as_deref()?),
        data_expression::Kind::Arithmetic(_) => expression.operands().find_map(labelled_source),
        _ => None,
    }
}

pub(crate) fn reference(expression: &DataExpression) -> Option<(&FieldReference, bool)> {
    match expression.kind.as_ref()? {
        data_expression::Kind::Stream(reference) => Some((reference, false)),
        data_expression::Kind::Record(reference) => Some((reference, true)),
        data_expression::Kind::Aggregate(aggregate) => reference(aggregate.input.as_deref()?),
        data_expression::Kind::Transform(transform) => {
            if matches!(transform.kind, Some(transform_expression::Kind::At(_))) {
                return None;
            }
            reference(transform.input.as_deref()?)
        }
        data_expression::Kind::Arithmetic(_) => expression.per_row_operands().find_map(reference),
        _ => None,
    }
}

pub(crate) fn source(expression: &DataExpression) -> Option<(bool, String)> {
    if let Some(at) = expression.at_record() {
        return Some((true, at.record_type.clone()));
    }
    reference(expression).map(|(reference, record)| (record, reference.identifier.clone()))
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::fallback_label;
    use dokime_protocol::model::{
        AtExpression, DataExpression, FieldReference, TransformExpression, data_expression, transform_expression,
    };
    use std::collections::BTreeSet;

    fn column(stream: &str, field: &str) -> DataExpression {
        DataExpression {
            label: String::new(),
            kind: Some(data_expression::Kind::Stream(FieldReference {
                identifier: stream.into(),
                field: field.into(),
            })),
        }
    }

    #[test]
    fn unlabelled_values_read_as_their_fields() {
        let sampled = DataExpression {
            label: String::new(),
            kind: Some(data_expression::Kind::Transform(Box::new(TransformExpression {
                input: Some(Box::new(column("environment", "light_lux"))),
                kind: Some(transform_expression::Kind::At(AtExpression {
                    record_type: "move".into(),
                    within_s: None,
                })),
            }))),
        };
        let mut taken = BTreeSet::from(["temperature".to_owned()]);

        // A Sampled Value Still Names Its Field, and a Name Already Shown Gains Its Source.
        assert_eq!(fallback_label(&sampled, &mut taken, 1), "light_lux");
        assert_eq!(fallback_label(&column("other", "temperature"), &mut taken, 2), "other temperature");
        assert_eq!(fallback_label(&column("other", "temperature"), &mut taken, 3), "temperature 3");
    }
}
