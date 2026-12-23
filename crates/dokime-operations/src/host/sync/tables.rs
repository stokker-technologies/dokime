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
use std::fmt::Display;
use std::sync::Arc;

// Third Party Imports
use arrow_array::builder::{BooleanBuilder, Float64Builder, Int64Builder, StringBuilder, TimestampMicrosecondBuilder};
use arrow_array::cast::AsArray;
use arrow_array::types::{
    Int8Type, Int16Type, Int32Type, TimestampMicrosecondType, TimestampMillisecondType, TimestampNanosecondType, TimestampSecondType,
    UInt8Type, UInt16Type, UInt32Type, UInt64Type,
};
use arrow_array::{
    Array, ArrayRef, ArrowPrimitiveType, Int64Array, RecordBatch, StringArray, StructArray, TimestampMicrosecondArray, make_array,
};
use arrow_buffer::NullBuffer;
use arrow_ipc::writer::StreamWriter;
use arrow_schema::{ArrowError, DataType, Field, Schema, TimeUnit};
use prost_types::Timestamp;

// Local Imports
use super::layouts::{layouts, table_name};
use super::transport::Transport;
use crate::host::Context;
use crate::{Error, Result};
use dokime_protocol::host::{
    CriterionStatus, CyclesGetRequest, ExecutionOutcome, ExecutionParameterSet, ExecutionsGetRequest, ExecutionsParametersRequest,
    ExecutionsStepsRequest, ResultStatus, StepStatus, execution_outcome,
};
use dokime_protocol::model::{Termination, Value, value};
use dokime_storage::{ExecutionCut, Store, frozen_schemas};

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
                (Column::Flag(builder), Cell::Flag(value)) => builder.append_option(value),
                (Column::Time(builder), Cell::Time(value)) => builder.append_option(value),
                (column, _) => append_null(column),
            }
        }
    }

    /// The Rows as One Publication Under `name`, or None When the Table Has None.
    fn part(self, name: String) -> Result<Option<Part>> {
        let (table, keys) = (self.name, self.keys);
        Ok(self.finish()?.map(|data| Part {
            table: table.into(),
            keys: keys.iter().map(|key| (*key).to_owned()).collect(),
            name,
            data,
        }))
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
        Ok(Some(encode(&[batch])?))
    }
}

impl Spans {
    fn read(store: &Store, cut: &ExecutionCut) -> Result<Self> {
        let mut spans = Vec::<(u64, u64, String)>::new();
        for mark in store.evidence_of_kinds(&cut.execution.identifier, &["step:start", "step:end"], cut.frontier)? {
            match mark.kind.as_str() {
                "step:start" => spans.push((mark.position, u64::MAX, mark.step)),
                _ => {
                    if let Some(span) = spans.iter_mut().rev().find(|span| span.2 == mark.step) {
                        span.1 = mark.position;
                    }
                }
            }
        }
        Ok(Self(spans))
    }

    fn step(&self, position: u64) -> Option<&str> {
        let index = self.0.partition_point(|span| span.0 <= position).checked_sub(1)?;
        let (_, end, step) = &self.0[index];
        (position <= *end).then_some(step.as_str())
    }
}

/// One Value in a Row.
enum Cell {
    Text(Option<String>),
    Count(i64),
    Number(Option<f64>),
    Flag(Option<bool>),
    Time(Option<i64>),
}

/// One Publication: Some of One Table's Rows as an Arrow IPC Stream, Under a Name Unique to Them.
struct Part {
    table: String,
    keys: Vec<String>,
    name: String,
    data: Vec<u8>,
}

impl Part {
    /// Publish These Rows; False When the Store Keeps No Tables Now.
    async fn send(self, transport: &Transport) -> Result<bool> {
        transport.publish(&self.table, self.keys, self.data, &self.name).await
    }
}

/// The Step Each Evidence Position Falls In: Steps Run One After Another, So Their Spans Never Overlap.
struct Spans(Vec<(u64, u64, String)>);

/* === Public Functions === */

/// Publish the Rows of a Sealed Execution This Host Ran: Its Execution, Cycle, Steps, Parameters and Criteria, and
/// One Table per Record Type and per Stream, Each Scalar Field a Column.
pub async fn publish(context: &Context, transport: &Transport, execution: &str) -> Result<()> {
    if !transport.publishes() {
        return Ok(());
    }
    for part in project(context, execution).await? {
        // A Store That Keeps No Tables Now Ends the Publication Before Any Stream Is Read.
        if !part.send(transport).await? {
            return Ok(());
        }
    }
    sources(&context.host.store(), execution, transport.chunk() / 2, |part| crate::host::block(part.send(transport)).and_then(|sent| sent))
}

/// Publish the Executions and Cycles Rows Again After Testers Changed Them Since They Were Sealed, Such as a Label
/// or Archiving, Here or on Another Host. Each Row Lands as an Upsert, So Power BI Shows the Merged Value.
pub async fn republish(context: &Context, transport: &Transport, executions: &[String], cycles: &[String]) -> Result<()> {
    if !transport.publishes() {
        return Ok(());
    }
    let mut rows = executions_table();
    for execution in executions {
        execution_row(context, &mut rows, execution).await?;
    }
    let mut cycle_rows = cycles_table();
    for cycle in cycles {
        match cycle_row(context, &mut cycle_rows, cycle).await {
            Err(Error::NotFound(_)) => {}
            outcome => outcome?,
        }
    }
    // Every Publication Takes a New Name, So the Landing Zone Takes It as the Newest Change of Those Rows.
    let edit = uuid::Uuid::now_v7();
    for table in [rows, cycle_rows] {
        let name = format!("edit-{edit}-{}", table.name);
        if let Some(part) = table.part(name)? {
            part.send(transport).await?;
        }
    }
    Ok(())
}

/* === Private Functions === */

/// Every Table's Rows for One Execution, Each With Its Name and Key Columns.
async fn project(context: &Context, execution: &str) -> Result<Vec<Part>> {
    let mut executions = executions_table();
    let cycle = execution_row(context, &mut executions, execution).await?;
    let mut cycles = cycles_table();
    cycle_row(context, &mut cycles, &cycle).await?;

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

    let mut criteria = Table::new(
        "criteria",
        &["execution_id", "criterion_id"],
        &[
            ("execution_id", DataType::Utf8),
            ("criterion_id", DataType::Utf8),
            ("ordinal", DataType::Int64),
            ("label", DataType::Utf8),
            ("passed", DataType::Boolean),
            ("evaluated_at", stamp()),
        ],
    );
    // What Each Criterion Judged, One Row per Check.
    let mut checks = Table::new(
        "checks",
        &["execution_id", "criterion_id", "ordinal"],
        &[
            ("execution_id", DataType::Utf8),
            ("criterion_id", DataType::Utf8),
            ("ordinal", DataType::Int64),
            ("label", DataType::Utf8),
            ("passed", DataType::Boolean),
            ("number", DataType::Float64),
            ("text", DataType::Utf8),
            ("min", DataType::Float64),
            ("max", DataType::Float64),
            ("equals", DataType::Utf8),
            ("unit", DataType::Utf8),
        ],
    );
    for criterion in read.criteria {
        let passed = match criterion.status() {
            CriterionStatus::Passed => Some(true),
            CriterionStatus::Failed => Some(false),
            _ => None,
        };
        let metadata = criterion.metadata.unwrap_or_default();
        criteria.push(vec![
            text(execution),
            text(&metadata.identifier),
            count(criterion.ordinal),
            text(&metadata.label),
            Cell::Flag(passed),
            time(criterion.evaluated_at),
        ]);
        for (ordinal, judged) in criterion.checks.into_iter().enumerate() {
            let check = judged.check.unwrap_or_default();
            let read = |value: Option<Value>| scalar(value.and_then(|value| value.kind));
            let (number, value) = read(check.value);
            let (equal, equals) = read(check.equals);
            checks.push(vec![
                text(execution),
                text(&metadata.identifier),
                count(ordinal as u64),
                text(&check.label),
                Cell::Flag(Some(judged.passed)),
                Cell::Number(number),
                Cell::Text(value),
                Cell::Number(read(check.min).0),
                Cell::Number(read(check.max).0),
                Cell::Text(equals.or(equal.map(|equal| equal.to_string()))),
                text(&check.unit),
            ]);
        }
    }

    // Each Document's Layout, for a Store That Draws Reports to Lay Them Out Over These Tables.
    let mut reports =
        Table::new("reports", &["report_id"], &[("report_id", DataType::Utf8), ("label", DataType::Utf8), ("layout", DataType::Utf8)]);
    for layout in layouts(&context.host.store().cut(execution)?)? {
        reports.push(vec![text(&layout.identifier), text(&layout.label), text(&layout.layout.to_string())]);
    }

    let mut parts = Vec::new();
    for table in [executions, cycles, steps, parameters, criteria, checks, reports] {
        let name = format!("{execution}-{}", table.name);
        parts.extend(table.part(name)?);
    }
    Ok(parts)
}

/// The Executions Table, Empty.
fn executions_table() -> Table {
    Table::new(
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
    )
}

/// The Cycles Table, Empty.
fn cycles_table() -> Table {
    Table::new(
        "cycles",
        &["cycle_id"],
        &[("cycle_id", DataType::Utf8), ("label", DataType::Utf8), ("created_at", stamp()), ("archived", DataType::Boolean)],
    )
}

/// Add an Execution's Row as It Reads Now, Returning the Cycle It Ran In.
async fn execution_row(context: &Context, executions: &mut Table, execution: &str) -> Result<String> {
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
        Cell::Flag(Some(summary.archived)),
        text(&detail.seal.iter().map(|byte| format!("{byte:02x}")).collect::<String>()),
    ]);
    Ok(detail.cycle_id)
}

/// Add a Cycle's Row as It Reads Now.
async fn cycle_row(context: &Context, cycles: &mut Table, cycle: &str) -> Result<()> {
    let read = crate::host::cycles::get::handle(context, CyclesGetRequest { name: cycle.into(), ..Default::default() }).await?;
    let value = read.value.unwrap_or_default();
    cycles.push(vec![
        text(cycle),
        text(&value.label),
        time(read.cycle.and_then(|cycle| cycle.created_at)),
        Cell::Flag(Some(value.archived)),
    ]);
    Ok(())
}

fn text(value: &str) -> Cell {
    Cell::Text(Some(value.to_owned()).filter(|value| !value.is_empty()))
}

fn time(at: Option<Timestamp>) -> Cell {
    Cell::Time(at.map(|at| at.seconds * 1_000_000 + i64::from(at.nanos) / 1_000))
}

fn stamp() -> DataType {
    DataType::Timestamp(TimeUnit::Microsecond, Some("UTC".into()))
}

/// One Table per Record Type and per Stream, in Parts of About `budget` Bytes, Each Sent Once Built So a Long Run's Rows
/// Never Gather in Memory; `send` Answers False to End.
fn sources(store: &Store, execution: &str, budget: usize, mut send: impl FnMut(Part) -> Result<bool>) -> Result<()> {
    let cut = store.cut(execution)?;
    let spans = Spans::read(store, &cut)?;
    let records = frozen_schemas(&cut.execution.catalog)?.records.into_iter().map(|record| (true, record.record_type));
    let streams = store.stream_names(execution)?.into_iter().map(|stream| (false, stream));
    for (record, source) in records.chain(streams) {
        let (table, key) = if record {
            (format!("record_{}", table_name(&source)), "position")
        } else {
            (format!("stream_{}", table_name(&source)), "sequence")
        };
        let mut pending = Vec::new();
        let mut size = 0;
        let mut sent = 0;
        let mut flush = |pending: &mut Vec<RecordBatch>| -> Result<bool> {
            if pending.is_empty() {
                return Ok(true);
            }
            let part = Part {
                table: table.clone(),
                keys: vec!["execution_id".into(), key.into()],
                name: format!("{execution}-{table}-{sent}"),
                data: encode(pending)?,
            };
            pending.clear();
            sent += 1;
            send(part)
        };
        // The Read's Own Error Type Carries No Publication Failure, So Its Outcome Is Kept Beside It.
        let mut outcome = Ok(true);
        store.source_rows(&cut, record, &source, |batch| {
            outcome = flatten(&batch, execution, &spans, key).map_err(arrow).and_then(|flat| {
                size += flat.get_array_memory_size();
                pending.push(flat);
                if size < budget {
                    return Ok(true);
                }
                size = 0;
                flush(&mut pending)
            });
            Ok(matches!(outcome, Ok(true)))
        })?;
        if !outcome? || !flush(&mut pending)? {
            return Ok(());
        }
    }
    Ok(())
}

/// One Batch of Stored Rows as Report Columns: the Execution, the Step, the Key, the Source Time, Then Each Scalar
/// Payload Field, Nested Fields Named by Their Path.
fn flatten(batch: &RecordBatch, execution: &str, spans: &Spans, key: &str) -> std::result::Result<RecordBatch, ArrowError> {
    let layout = |name: &str| ArrowError::SchemaError(format!("Stored Rows Hold No {name}"));
    let storage = batch.column_by_name("_storage").and_then(|column| column.as_struct_opt()).ok_or_else(|| layout("_storage"))?;
    let positions =
        storage.column_by_name("position").and_then(|column| column.as_primitive_opt::<UInt64Type>()).ok_or_else(|| layout("position"))?;
    let keys = storage.column_by_name(key).ok_or_else(|| layout(key))?;
    let times = storage.column_by_name("source_time").ok_or_else(|| layout("source_time"))?;
    let mut fields = vec![
        Field::new("execution_id", DataType::Utf8, false),
        Field::new("step_id", DataType::Utf8, true),
        Field::new(key, DataType::Int64, false),
        Field::new("source_time", DataType::Timestamp(TimeUnit::Microsecond, Some("UTC".into())), true),
    ];
    let mut columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(vec![execution; batch.num_rows()])),
        Arc::new(positions.iter().map(|position| position.and_then(|position| spans.step(position))).collect::<StringArray>()),
        scalar_column(key, keys)?.ok_or_else(|| layout(key))?,
        scalar_column("source_time", times)?.ok_or_else(|| layout("source_time"))?,
    ];
    if let Some(payload) = batch.column_by_name("payload").and_then(|column| column.as_struct_opt()) {
        leaves("", payload, None, &mut fields, &mut columns)?;
    }
    RecordBatch::try_new(Arc::new(Schema::new(fields)), columns)
}

/// Each Scalar Field Under `parent` as a Column, Null Wherever an Enclosing Struct Is; Lists, Maps and Bytes Have No Report Column.
fn leaves(
    prefix: &str, parent: &StructArray, absent: Option<&NullBuffer>, fields: &mut Vec<Field>, columns: &mut Vec<ArrayRef>,
) -> std::result::Result<(), ArrowError> {
    let absent = NullBuffer::union(absent, parent.nulls());
    for (field, column) in parent.fields().iter().zip(parent.columns()) {
        let name = format!("{prefix}{}", field.name());
        if let Some(nested) = column.as_struct_opt() {
            leaves(&format!("{name}_"), nested, absent.as_ref(), fields, columns)?;
            continue;
        }
        let column = match &absent {
            Some(absent) => make_array(column.to_data().into_builder().nulls(NullBuffer::union(Some(absent), column.nulls())).build()?),
            None => column.clone(),
        };
        if let Some(column) = scalar_column(&name, &column)? {
            fields.push(Field::new(name, column.data_type().clone(), true));
            columns.push(column);
        }
    }
    Ok(())
}

/// A Column in a Type Delta Tables Hold: Integers as Int64, Times as UTC Microseconds; None for Other Kinds. A Value Beyond
/// Those Ranges Fails Naming Its Column.
fn scalar_column(name: &str, column: &ArrayRef) -> std::result::Result<Option<ArrayRef>, ArrowError> {
    fn wide<T: ArrowPrimitiveType<Native: Display>>(
        name: &str, column: &ArrayRef, convert: impl Fn(T::Native) -> Option<i64>,
    ) -> std::result::Result<ArrayRef, ArrowError> {
        let values =
            column.as_primitive::<T>().iter().map(|value| value.map(|value| convert(value).ok_or_else(|| beyond(name, value))).transpose());
        Ok(Arc::new(values.collect::<std::result::Result<Int64Array, _>>()?))
    }
    fn micros<T: ArrowPrimitiveType<Native = i64>>(
        name: &str, column: &ArrayRef, scale: impl Fn(i64) -> Option<i64>,
    ) -> std::result::Result<ArrayRef, ArrowError> {
        let values =
            column.as_primitive::<T>().iter().map(|value| value.map(|value| scale(value).ok_or_else(|| beyond(name, value))).transpose());
        Ok(Arc::new(values.collect::<std::result::Result<TimestampMicrosecondArray, _>>()?.with_timezone("UTC")))
    }
    Ok(Some(match column.data_type() {
        DataType::Boolean | DataType::Float32 | DataType::Float64 | DataType::Utf8 | DataType::LargeUtf8 | DataType::Int64 => {
            column.clone()
        }
        DataType::Int8 => wide::<Int8Type>(name, column, |value| Some(value.into()))?,
        DataType::Int16 => wide::<Int16Type>(name, column, |value| Some(value.into()))?,
        DataType::Int32 => wide::<Int32Type>(name, column, |value| Some(value.into()))?,
        DataType::UInt8 => wide::<UInt8Type>(name, column, |value| Some(value.into()))?,
        DataType::UInt16 => wide::<UInt16Type>(name, column, |value| Some(value.into()))?,
        DataType::UInt32 => wide::<UInt32Type>(name, column, |value| Some(value.into()))?,
        DataType::UInt64 => wide::<UInt64Type>(name, column, |value| i64::try_from(value).ok())?,
        DataType::Timestamp(TimeUnit::Second, _) => micros::<TimestampSecondType>(name, column, |value| value.checked_mul(1_000_000))?,
        DataType::Timestamp(TimeUnit::Millisecond, _) => {
            micros::<TimestampMillisecondType>(name, column, |value| value.checked_mul(1_000))?
        }
        DataType::Timestamp(TimeUnit::Microsecond, _) => micros::<TimestampMicrosecondType>(name, column, Some)?,
        DataType::Timestamp(TimeUnit::Nanosecond, _) => {
            micros::<TimestampNanosecondType>(name, column, |value| Some(value.div_euclid(1_000)))?
        }
        _ => return Ok(None),
    }))
}

/// A Value a Report Table Cannot Hold, Named by Its Column.
fn beyond(name: &str, value: impl Display) -> ArrowError {
    ArrowError::ComputeError(format!("Column {name} Holds {value}, Beyond the Signed 64-Bit Range of Report Tables"))
}

/// Batches of One Schema as One Arrow IPC Stream.
fn encode(batches: &[RecordBatch]) -> Result<Vec<u8>> {
    let mut writer = StreamWriter::try_new(Vec::new(), &batches[0].schema()).map_err(arrow)?;
    for batch in batches {
        writer.write(batch).map_err(arrow)?;
    }
    writer.into_inner().map_err(arrow)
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
        Some(value::Kind::File(file)) => (None, Some(file.name)),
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
    use std::sync::Arc;

    use arrow_array::cast::AsArray;
    use arrow_array::types::{Int64Type, TimestampMicrosecondType};
    use arrow_array::{
        Array, ArrayRef, BinaryArray, Float64Array, RecordBatch, StructArray, TimestampNanosecondArray, TimestampSecondArray, UInt32Array,
        UInt64Array,
    };
    use arrow_schema::{DataType, Field, Fields, Schema, TimeUnit};

    use super::{Spans, flatten};

    #[test]
    fn stored_rows_flatten_to_report_columns() {
        // Two Rows: the First Inside a Step, the Second After It Ended
        let storage = StructArray::from(vec![
            (Arc::new(Field::new("position", DataType::UInt64, false)), Arc::new(UInt64Array::from(vec![5, 9])) as ArrayRef),
            (Arc::new(Field::new("sequence", DataType::UInt64, false)), Arc::new(UInt64Array::from(vec![0, 1])) as ArrayRef),
            (
                Arc::new(Field::new("source_time", DataType::Timestamp(TimeUnit::Nanosecond, Some("UTC".into())), true)),
                Arc::new(TimestampNanosecondArray::from(vec![1_500, 2_500]).with_timezone("UTC")) as ArrayRef,
            ),
        ]);
        // The Second Supply Is Absent, Though Its Child Still Holds a Stored Value
        let volts = Field::new("volts", DataType::Float64, true);
        let supply = StructArray::try_new(
            vec![volts].into(),
            vec![Arc::new(Float64Array::from(vec![24.0, 30.0])) as ArrayRef],
            Some(vec![true, false].into()),
        )
        .unwrap();
        let payload = StructArray::from(vec![
            (Arc::new(Field::new("count", DataType::UInt32, true)), Arc::new(UInt32Array::from(vec![3, 4])) as ArrayRef),
            (Arc::new(Field::new("supply", supply.data_type().clone(), true)), Arc::new(supply) as ArrayRef),
            (Arc::new(Field::new("blob", DataType::Binary, true)), Arc::new(BinaryArray::from(vec![b"a".as_ref(), b"b"])) as ArrayRef),
        ]);
        let schema = Schema::new(Fields::from(vec![
            Field::new("_storage", storage.data_type().clone(), false),
            Field::new("payload", payload.data_type().clone(), false),
        ]));
        let batch = RecordBatch::try_new(Arc::new(schema), vec![Arc::new(storage), Arc::new(payload)]).unwrap();
        let spans = Spans(vec![(2, 7, "measure".into())]);

        // Flatten Into the Execution, Step, Key, Time and Scalar Payload Columns
        let flat = flatten(&batch, "run", &spans, "sequence").unwrap();
        let names = flat.schema().fields().iter().map(|field| field.name().clone()).collect::<Vec<_>>();
        assert_eq!(names, ["execution_id", "step_id", "sequence", "source_time", "count", "supply_volts"]);
        let steps = flat.column(1).as_string::<i32>();
        assert_eq!((steps.value(0), steps.is_null(1)), ("measure", true));
        assert_eq!(flat.column(2).as_primitive::<Int64Type>().values().to_vec(), vec![0, 1]);
        assert_eq!(flat.column(3).as_primitive::<TimestampMicrosecondType>().values().to_vec(), vec![1, 2]);
        assert_eq!(flat.column(4).as_primitive::<Int64Type>().values().to_vec(), vec![3, 4]);
        assert!(flat.column(5).is_null(1));
    }

    #[test]
    fn unrepresentable_values_fail_naming_their_column() {
        let unsigned = Arc::new(UInt64Array::from(vec![u64::MAX])) as ArrayRef;
        let seconds = Arc::new(TimestampSecondArray::from(vec![i64::MAX])) as ArrayRef;
        for (name, column) in [("count", unsigned), ("started", seconds)] {
            let error = super::scalar_column(name, &column).unwrap_err();
            assert!(error.to_string().contains(name), "{error}");
        }
    }

    #[test]
    fn enum_names_read_as_words() {
        assert_eq!(super::words("TERMINATION_NOT_RUN", "TERMINATION_"), "Not Run");
        assert_eq!(super::words("RESULT_STATUS_PASSED", "RESULT_STATUS_"), "Passed");
    }
}
