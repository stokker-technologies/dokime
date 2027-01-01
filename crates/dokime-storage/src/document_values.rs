/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Fixed Document Values

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::cmp::Ordering;
use std::iter;
use std::num::NonZeroUsize;

// Third Party Imports
use arrow_array::TimestampNanosecondArray;
use arrow_array::{StructArray, UInt64Array};
use arrow_schema::DataType;
use harmos_query::transform::{FieldPath, FieldPathExecution};

// Local Imports
use crate::telemetry::aggregates;
use crate::{
    BatchSelection, Error, ExecutionCut, ExecutionState, NumericWindow, Result, Store, expressions, plot_selection,
    scalar::{self, ScalarValue},
};
use dokime_protocol::model::Aggregate;
use dokime_protocol::model::DataExpression;
use dokime_protocol::model::PlotFilter;
use dokime_protocol::model::Value;

use dokime_protocol::model::data_expression;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    pub fn document_value(&self, cut: &ExecutionCut, expression: &DataExpression) -> Result<Value> {
        self.document_value_filtered(cut, expression, &[])
    }
    pub fn document_value_filtered(&self, cut: &ExecutionCut, expression: &DataExpression, filters: &[PlotFilter]) -> Result<Value> {
        match self.document_scalar(cut, expression, filters)? {
            Some(value) => scalar::wire(&value),
            None => Err(Error::Data("capture matching evidence before evaluating this expression")),
        }
    }
    /// A Number a Plot Is Drawn Against; None While the Execution Has No Value for It, as for an Optional Parameter Left Empty.
    pub fn document_number(&self, cut: &ExecutionCut, expression: &DataExpression) -> Result<Option<f64>> {
        match self.document_scalar(cut, expression, &[])? {
            None | Some(ScalarValue::Missing | ScalarValue::Null) => Ok(None),
            Some(ScalarValue::Text(_) | ScalarValue::Bool(_)) => Err(Error::Declaration("Read Number: Select a Numeric Scalar".into())),
            Some(value) => Ok(scalar::number(&value).filter(|number| number.is_finite())),
        }
    }
    fn document_scalar(&self, cut: &ExecutionCut, expression: &DataExpression, filters: &[PlotFilter]) -> Result<Option<ScalarValue>> {
        if let Some(data_expression::Kind::Aggregate(aggregate)) = &expression.kind {
            let _span = tracing::debug_span!("document.reduce").entered();
            let input = aggregate.input.as_deref().ok_or(Error::Data("supply the aggregate input"))?;
            let kind = Aggregate::try_from(aggregate.kind).map_err(|_| Error::Data("select a reducer"))?;
            return self.reduce_expression(cut, input, filters, kind, aggregate.percentile).map(Some);
        }
        let mut selected = None;
        self.expression_values(cut, expression, None, filters, |_, _, value, _| {
            if !matches!(value, ScalarValue::Missing | ScalarValue::Null) {
                selected = Some(value);
            }
            Ok(())
        })?;
        Ok(selected)
    }
    pub(crate) fn reduce_expression(
        &self, cut: &ExecutionCut, expression: &DataExpression, filters: &[PlotFilter], kind: Aggregate, percentile: f64,
    ) -> Result<ScalarValue> {
        let numeric = if let Some(data_expression::Kind::Stream(reference)) = &expression.kind {
            let codec = self.source_codec(cut, &(false, reference.identifier.clone()))?;
            let empty = codec.batch(&[])?;
            matches!(
                FieldPath::from(format!("payload.{}", reference.field).as_str()).field(empty.schema().as_ref())?.data_type(),
                DataType::Int64 | DataType::UInt64 | DataType::Float64
            )
        } else {
            false
        };
        if numeric
            && kind != Aggregate::Median
            && let Some(data_expression::Kind::Stream(reference)) = &expression.kind
        {
            let (reader, _cancellation) = self.read_session()?;
            *reader.projection.lock().map_err(|_| Error::Data("restart after the document projection lock failed"))? =
                Some(expressions::Projection {
                    cut: cut.clone(),
                    stream: reference.identifier.clone(),
                    fields: Default::default(),
                    filters: filters.to_vec(),
                    grouping: None,
                    group: None,
                });
            let window = NumericWindow {
                execution: &cut.execution.identifier,
                stream: &reference.identifier,
                field: &reference.field,
                after: 0,
                through: cut.frontier,
                start_ns: i64::MIN,
                end_ns: i64::MAX,
                bins: NonZeroUsize::MIN,
                steady: false,
            };
            let moments = reader.numeric_summary(window)?;
            if moments.count == 0 {
                return Ok(if kind == Aggregate::Count { ScalarValue::Signed(0) } else { ScalarValue::Missing });
            }
            let answer = match kind {
                Aggregate::Count => Some(ScalarValue::Signed(moments.count as i64)),
                Aggregate::Min => Some(moments.min.clone()),
                Aggregate::Max => Some(moments.max.clone()),
                Aggregate::First => Some(moments.first.clone()),
                Aggregate::Last => Some(moments.last.clone()),
                Aggregate::Sum => Some(moments.sum.clone()),
                Aggregate::Mean => Some(moments.average.clone()),
                Aggregate::Stddev => Some(ScalarValue::Float(moments.standard_deviation)),
                Aggregate::Rms => Some(ScalarValue::Float(moments.rms)),
                Aggregate::Percentile if percentile.is_finite() && (0.0..=100.0).contains(&percentile) && percentile.fract() == 0.0 => {
                    // An Open Execution's Live Tile Reads the Field's Incremental Histogram Instead of Ranking the Whole Run on
                    // Every Refresh; the Closed Run Ranks Exactly.
                    let live = (cut.state == ExecutionState::Open)
                        .then(|| reader.envelope(window))
                        .transpose()?
                        .flatten()
                        .and_then(|envelope| envelope.grid()?.percentile(percentile as u8));
                    match live {
                        Some(value) => Some(ScalarValue::Float(value)),
                        None => Some(reader.ranks(window, &[percentile as u8])?[&(percentile as u8)].clone()),
                    }
                }
                _ => None,
            };
            if let Some(answer) = answer {
                return Ok(answer);
            }
        }
        let mut edge = None;
        if matches!(kind, Aggregate::First | Aggregate::Last) {
            self.expression_values(cut, expression, None, filters, |_, _, value, _| {
                if !matches!(value, ScalarValue::Missing | ScalarValue::Null) && (edge.is_none() || kind == Aggregate::Last) {
                    edge = Some(value);
                }
                Ok(())
            })?;
            return Ok(edge.unwrap_or(ScalarValue::Missing));
        }
        if kind == Aggregate::Median
            || kind == Aggregate::Percentile && percentile.is_finite() && (0.0..=100.0).contains(&percentile) && percentile.fract() == 0.0
        {
            let statistics = if kind == Aggregate::Median {
                harmos_query::Aggregate::Median
            } else {
                harmos_query::Aggregate::Percentile(percentile as u8)
            };
            let mut values = aggregates::rank_values(
                |push| self.expression_values(cut, expression, None, filters, |_, _, value, _| push(value)),
                &[statistics],
                self.storage_settings().query_bytes.get(),
            )?;
            return Ok(values.remove(0));
        }
        let mut accumulator = expressions::accumulator(kind, percentile)?;
        self.expression_values(cut, expression, None, filters, |position, _, value, _| {
            accumulator.push(position, &value)?;
            Ok(())
        })?;
        let value = accumulator.finish(&mut || Ok(()))?;
        Ok(if kind == Aggregate::Count {
            match value {
                ScalarValue::Unsigned(count) => ScalarValue::Signed(count as i64),
                value => value,
            }
        } else {
            value
        })
    }
    pub fn document_distinct(
        &self, cuts: &[&ExecutionCut], expression: &DataExpression, order: Option<&DataExpression>, filters: &[PlotFilter], offset: usize,
        maximum: usize,
    ) -> Result<(Vec<Value>, u64)> {
        let mut values = Vec::<(ScalarValue, ScalarValue)>::new();
        for cut in cuts {
            self.expression_values(cut, expression, order, filters, |_, _, value, ordering| {
                if matches!(value, ScalarValue::Missing | ScalarValue::Null) {
                    return Ok(());
                }
                if !values.iter().any(|(v, _)| v.compare(&value).is_ok_and(|o| o.is_eq())) {
                    if values.len().saturating_mul(256) > self.storage_settings().query_bytes.get() {
                        return Err(Error::Data("narrow distinct values to fit the configured query budget"));
                    }
                    values.push((value.clone(), ordering.unwrap_or(value)));
                }
                Ok(())
            })?;
        }
        if order.is_some() {
            values.sort_by(|a, b| a.1.compare(&b.1).unwrap_or(Ordering::Equal));
        }
        let total = values.len() as u64;
        let page = values.into_iter().skip(offset).take(maximum).map(|(v, _)| scalar::wire(&v)).collect::<Result<Vec<_>>>()?;
        Ok((page, total))
    }
    fn expression_values(
        &self, cut: &ExecutionCut, expression: &DataExpression, order: Option<&DataExpression>, filters: &[PlotFilter],
        mut read: impl FnMut(u64, i64, ScalarValue, Option<ScalarValue>) -> Result<()>,
    ) -> Result<()> {
        let source = plot_selection::source(expression);
        let expressions = iter::once(expression.clone())
            .chain(order.cloned())
            .chain(filters.iter().filter_map(|f| f.expression.clone()))
            .collect::<Vec<_>>();
        if source.is_none() {
            return read(0, 0, self.constant_expression(cut, expression)?, None);
        }
        let source = source.unwrap();
        self.evaluate(
            cut,
            source.clone(),
            BatchSelection {
                execution: &cut.execution.identifier,
                stream: &source.1,
                after: 0,
                through: cut.frontier,
                start_ns: i64::MIN,
                end_ns: i64::MAX,
            },
            &expressions,
            |evaluation, batch| {
                let metadata = batch.column(0).as_any().downcast_ref::<StructArray>().unwrap();
                let positions = metadata.column_by_name("position").unwrap().as_any().downcast_ref::<UInt64Array>().unwrap();
                let times = metadata.column_by_name("source_time").unwrap().as_any().downcast_ref::<TimestampNanosecondArray>().unwrap();
                for row in 0..batch.num_rows() {
                    let mut keep = true;
                    for filter in filters {
                        keep &= evaluation.filter(filter, &batch, row)?;
                    }
                    if keep {
                        read(
                            positions.value(row),
                            times.value(row),
                            evaluation.value(expression, &batch, row, 0)?,
                            order.map(|order| evaluation.value(order, &batch, row, 0)).transpose()?,
                        )?;
                    }
                }
                Ok(true)
            },
        )
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
