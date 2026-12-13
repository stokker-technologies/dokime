/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Reporting Tables of a Sealed Execution, Such as Power BI Reads

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::sync::Arc;

// Third Party Imports
use arrow_array::builder::{BooleanBuilder, Float64Builder, Int64Builder, StringBuilder, TimestampMicrosecondBuilder};
use arrow_array::{ArrayRef, RecordBatch};
use arrow_ipc::writer::StreamWriter;
use arrow_schema::{DataType, Field, Schema, TimeUnit};
use prost_types::Timestamp;

// Local Imports
use super::transport::Transport;
use crate::host::Context;
use crate::{Error, Result};
use dokime_protocol::host::{
    CyclesGetRequest, ExecutionOutcome, ExecutionParameterSet, ExecutionsGetRequest, ExecutionsParametersRequest, ExecutionsStepsRequest,
    ResultStatus, StepStatus, execution_outcome,
};
use dokime_protocol::model::{Termination, value};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// One Column Under Construction.
enum Column {
    Text(StringBuilder),
    Count(Int64Builder),
    Number(Float64Builder),
    Flag(BooleanBuilder),
    Time(TimestampMicrosecondBuilder),
}

/// Rows of One Table, Built Column by Column in Declaration Order.
struct Table {
    name: &'static str,
    keys: &'static [&'static str],
    fields: Vec<Field>,
    columns: Vec<Column>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Table {
    fn new(name: &'static str, keys: &'static [&'static str], columns: &[(&str, DataType)]) -> Self {
        let fields = columns.iter().map(|(name, kind)| Field::new(*name, kind.clone(), !keys.contains(name))).collect();
        let columns = columns
            .iter()
            .map(|(_, kind)| match kind {
                DataType::Int64 => Column::Count(Int64Builder::new()),
                DataType::Float64 => Column::Number(Float64Builder::new()),
                DataType::Boolean => Column::Flag(BooleanBuilder::new()),
                DataType::Timestamp(..) => Column::Time(TimestampMicrosecondBuilder::new().with_timezone("UTC")),
                _ => Column::Text(StringBuilder::new()),
            })
            .collect();
        Self { name, keys, fields, columns }
    }

    /// Append One Row; Each Cell Must Match Its Column's Kind.
    fn push(&mut self, row: Vec<Cell>) {
        for (column, cell) in self.columns.iter_mut().zip(row) {
            match (column, cell) {
                (Column::Text(builder), Cell::Text(value)) => builder.append_option(value),
                (Column::Count(builder), Cell::Count(value)) => builder.append_value(value),
                (Column::Number(builder), Cell::Number(value)) => builder.append_option(value),
                (Column::Flag(builder), Cell::Flag(value)) => builder.append_value(value),
                (Column::Time(builder), Cell::Time(value)) => builder.append_option(value),
                (column, _) => append_null(column),
            }
        }
    }

    /// The Rows as One Arrow IPC Stream, or None When the Table Has None.
    fn finish(mut self) -> Result<Option<Vec<u8>>> {
        let columns = self
            .columns
            .iter_mut()
            .map(|column| -> ArrayRef {
                match column {
                    Column::Text(builder) => Arc::new(builder.finish()),
                    Column::Count(builder) => Arc::new(builder.finish()),
                    Column::Number(builder) => Arc::new(builder.finish()),
                    Column::Flag(builder) => Arc::new(builder.finish()),
                    Column::Time(builder) => Arc::new(builder.finish()),
                }
            })
            .collect::<Vec<_>>();
        let batch = RecordBatch::try_new(Arc::new(Schema::new(self.fields)), columns).map_err(arrow)?;
        if batch.num_rows() == 0 {
            return Ok(None);
        }
        let mut writer = StreamWriter::try_new(Vec::new(), &batch.schema()).map_err(arrow)?;
        writer.write(&batch).map_err(arrow)?;
        Ok(Some(writer.into_inner().map_err(arrow)?))
    }
}

/// One Value in a Row.
enum Cell {
    Text(Option<String>),
    Count(i64),
    Number(Option<f64>),
    Flag(bool),
    Time(Option<i64>),
}

/* === Public Functions === */

/// Publish the Executions, Cycles, Steps and Parameters Rows of a Sealed Execution This Host Ran.
pub async fn publish(context: &Context, transport: &Transport, execution: &str) -> Result<()> {
    if !transport.publishes() {
        return Ok(());
    }
    for (table, data) in project(context, execution).await? {
        let keys = table.1.iter().map(|key| (*key).to_owned()).collect();
        transport.publish(table.0, keys, data, &format!("{execution}-{}", table.0)).await?;
    }
    Ok(())
}

/* === Private Functions === */

/// Every Table's Rows for One Execution, Each With Its Name and Key Columns.
async fn project(context: &Context, execution: &str) -> Result<Vec<((&'static str, &'static [&'static str]), Vec<u8>)>> {
    let text = |value: &str| Cell::Text(Some(value.to_owned()).filter(|value| !value.is_empty()));
    let time = |at: Option<Timestamp>| Cell::Time(at.map(|at| at.seconds * 1_000_000 + i64::from(at.nanos) / 1_000));
    let stamp = || DataType::Timestamp(TimeUnit::Microsecond, Some("UTC".into()));
    let read = crate::host::executions::get::handle(
        context,
        ExecutionsGetRequest {
            name: execution.into(),
            ..Default::default()
        },
    )
    .await?;
    let detail = read.execution.ok_or_else(|| Error::Invalid("Publish Tables: Read the Execution".into()))?;
    let summary = detail.summary.clone().unwrap_or_default();
    let (outcome, reason) = outcome(detail.outcome.as_ref().or(summary.outcome.as_ref()));

    let mut executions = Table::new(
        "executions",
        &["execution_id"],
        &[
            ("execution_id", DataType::Utf8),
            ("cycle_id", DataType::Utf8),
            ("case_id", DataType::Utf8),
            ("label", DataType::Utf8),
            ("suite", DataType::Utf8),
            ("template", DataType::Utf8),
            ("operator", DataType::Utf8),
            ("machine", DataType::Utf8),
            ("outcome", DataType::Utf8),
            ("outcome_reason", DataType::Utf8),
            ("started_at", stamp()),
            ("finished_at", stamp()),
            ("step_count", DataType::Int64),
            ("archived", DataType::Boolean),
            ("seal", DataType::Utf8),
        ],
    );
    let label = read.value.as_ref().map(|value| value.label.clone()).unwrap_or_default();
    executions.push(vec![
        text(execution),
        text(&detail.cycle_id),
        text(&summary.case_id),
        text(&label),
        text(&detail.admitted_suite.as_ref().map(|suite| suite.label.clone()).unwrap_or_default()),
        text(&detail.admitted_template.as_ref().map(|template| template.label.clone()).unwrap_or_default()),
        text(&summary.operator),
        text(&summary.machine),
        text(&outcome),
        text(&reason),
        time(detail.started_at),
        time(detail.finished_at),
        count(detail.step_count),
        Cell::Flag(summary.archived),
        text(&detail.seal.iter().map(|byte| format!("{byte:02x}")).collect::<String>()),
    ]);

    let mut cycles = Table::new(
        "cycles",
        &["cycle_id"],
        &[("cycle_id", DataType::Utf8), ("label", DataType::Utf8), ("created_at", stamp()), ("archived", DataType::Boolean)],
    );
    let cycle = crate::host::cycles::get::handle(
        context,
        CyclesGetRequest {
            name: detail.cycle_id.clone(),
            ..Default::default()
        },
    )
    .await?;
    let value = cycle.value.unwrap_or_default();
    cycles.push(vec![
        text(&detail.cycle_id),
        text(&value.label),
        time(cycle.cycle.and_then(|cycle| cycle.created_at)),
        Cell::Flag(value.archived),
    ]);

    let mut steps = Table::new(
        "steps",
        &["execution_id", "step_id"],
        &[
            ("execution_id", DataType::Utf8),
            ("step_id", DataType::Utf8),
            ("ordinal", DataType::Int64),
            ("label", DataType::Utf8),
            ("status", DataType::Utf8),
            ("started_at", stamp()),
            ("finished_at", stamp()),
            ("measurement_count", DataType::Int64),
            ("criterion_count", DataType::Int64),
            ("message", DataType::Utf8),
        ],
    );
    let read = crate::host::executions::steps::handle(context, ExecutionsStepsRequest { name: execution.into(), at: None }).await?;
    for step in read.steps {
        let status = StepStatus::try_from(step.status).map(|status| words(status.as_str_name(), "STEP_STATUS_")).unwrap_or_default();
        steps.push(vec![
            text(execution),
            text(&step.step_id),
            count(step.ordinal),
            text(&step.metadata.map(|metadata| metadata.label).unwrap_or_default()),
            text(&status),
            time(step.started_at),
            time(step.finished_at),
            count(step.measurement_count),
            count(step.criterion_count),
            text(&step.detail.map(|detail| detail.message).unwrap_or_default()),
        ]);
    }

    let mut parameters = Table::new(
        "parameters",
        &["execution_id", "direction", "name"],
        &[
            ("execution_id", DataType::Utf8),
            ("direction", DataType::Utf8),
            ("name", DataType::Utf8),
            ("label", DataType::Utf8),
            ("number", DataType::Float64),
            ("text", DataType::Utf8),
            ("unit", DataType::Utf8),
        ],
    );
    for (set, direction) in [(ExecutionParameterSet::Inputs, "Input"), (ExecutionParameterSet::Outputs, "Output")] {
        let request = ExecutionsParametersRequest {
            name: execution.into(),
            set: set as i32,
            at: None,
        };
        for parameter in crate::host::executions::parameters::handle(context, request).await?.parameters {
            let (number, value) = scalar(parameter.value.and_then(|value| value.kind));
            parameters.push(vec![
                text(execution),
                text(direction),
                text(&parameter.name),
                text(&parameter.metadata.map(|metadata| metadata.label).unwrap_or_default()),
                Cell::Number(number),
                Cell::Text(value),
                text(&parameter.unit.map(|unit| unit.symbol).unwrap_or_default()),
            ]);
        }
    }

    let mut tables = Vec::new();
    for table in [executions, cycles, steps, parameters] {
        let (name, keys) = (table.name, table.keys);
        if let Some(data) = table.finish()? {
            tables.push(((name, keys), data));
        }
    }
    Ok(tables)
}

/// An Outcome as Words a Report Shows, and Its Reason.
fn outcome(outcome: Option<&ExecutionOutcome>) -> (String, String) {
    match outcome.and_then(|outcome| outcome.attribution.as_ref()) {
        Some(execution_outcome::Attribution::Evaluated(evaluated)) => (status(evaluated.status), evaluated.reason.clone()),
        Some(execution_outcome::Attribution::Declared(declared)) => (status(declared.status), declared.reason.clone()),
        Some(execution_outcome::Attribution::NotEvaluated(unevaluated)) => (
            Termination::try_from(unevaluated.termination)
                .map(|termination| words(termination.as_str_name(), "TERMINATION_"))
                .unwrap_or_default(),
            unevaluated.reason.clone(),
        ),
        None => (String::new(), String::new()),
    }
}

fn status(status: i32) -> String {
    ResultStatus::try_from(status).map(|status| words(status.as_str_name(), "RESULT_STATUS_")).unwrap_or_default()
}

/// `PREFIX_NOT_RUN` as "Not Run".
/// A Count as Delta Tables Hold It: Signed, Since Power BI Has No Unsigned Columns.
fn count(value: u64) -> Cell {
    Cell::Count(i64::try_from(value).unwrap_or(i64::MAX))
}

fn words(name: &str, prefix: &str) -> String {
    name.trim_start_matches(prefix)
        .split('_')
        .map(|word| {
            let mut letters = word.chars();
            letters.next().map(|first| first.to_string() + &letters.as_str().to_lowercase()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A Parameter Value as a Number When It Is One, Else as Text.
fn scalar(kind: Option<value::Kind>) -> (Option<f64>, Option<String>) {
    match kind {
        Some(value::Kind::Number(number)) => (Some(number), None),
        Some(value::Kind::Integer(number)) => (Some(number as f64), None),
        Some(value::Kind::UnsignedInteger(number)) => (Some(number as f64), None),
        Some(value::Kind::Boolean(flag)) => (None, Some(flag.to_string())),
        Some(value::Kind::Text(text)) => (None, Some(text)),
        Some(value::Kind::Datetime(at)) => (None, Some(at.to_string())),
        Some(value::Kind::Exact(exact)) => {
            let sign = if exact.negative { "-" } else { "" };
            let number = format!("{sign}{}/{}", exact.numerator, exact.denominator);
            let parsed = exact
                .numerator
                .parse::<f64>()
                .ok()
                .zip(exact.denominator.parse::<f64>().ok())
                .map(|(n, d)| if exact.negative { -n / d } else { n / d });
            (parsed, parsed.is_none().then_some(number))
        }
        Some(value::Kind::List(_) | value::Kind::Data(_)) | Some(value::Kind::Null(_)) | None => (None, None),
    }
}

fn append_null(column: &mut Column) {
    match column {
        Column::Text(builder) => builder.append_null(),
        Column::Count(builder) => builder.append_null(),
        Column::Number(builder) => builder.append_null(),
        Column::Flag(builder) => builder.append_null(),
        Column::Time(builder) => builder.append_null(),
    }
}

fn arrow(source: arrow_schema::ArrowError) -> Error {
    Error::Invalid(format!("Publish Tables: {source}"))
}

/* === Tests === */

#[cfg(test)]
mod tests {
    #[test]
    fn enum_names_read_as_words() {
        assert_eq!(super::words("TERMINATION_NOT_RUN", "TERMINATION_"), "Not Run");
        assert_eq!(super::words("RESULT_STATUS_PASSED", "RESULT_STATUS_"), "Passed");
    }
}
