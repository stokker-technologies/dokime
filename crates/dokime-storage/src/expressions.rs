/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Projected Expression Evaluation

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    iter,
    num::NonZeroU32,
    sync::Arc,
    task::{Context, Poll, Waker},
};

// Third Party Imports
use arrow_array::TimestampNanosecondArray;
use arrow_array::{Array, ArrayRef, BooleanArray, Float64Array, Int64Array, RecordBatch, StringArray, StructArray, UInt64Array};
use arrow_schema::{DataType, Field, Fields, Schema, SchemaRef};
use arrow_select::filter::filter_record_batch;
use harmos_domain::Identifier;
use harmos_domain::model::storage::query::{self, StreamSelection, TimeMerge, TimeMergeMode};
use harmos_domain::model::storage::{PayloadEncoding, ReadLimits, SchemaKey, StorageCursor, StoreHistory};
use harmos_query::TableReader;
use harmos_query::batches::{BatchPage, BatchReader, QueryFuture};
use harmos_query::merge::TimeMergeReader;
use harmos_query::{
    Accumulator, Table, TableWriter,
    transform::{
        FieldPath, FieldPathExecution, Transform,
        sort::{Sort, SortKey},
    },
};
use prost::Message;

// Local Imports
use crate::{
    BatchSelection, Error, ExecutionCut, NumericWindow, Result, Sample, Store, plot_selection, records,
    scalar::{self, Agg, ScalarValue},
    telemetry::codec::Codec,
};
use dokime_protocol::host::evidence::RecordsAppendRequest;
use dokime_protocol::model::Aggregate;
use dokime_protocol::model::ArithmeticOperator;
use dokime_protocol::model::DataExpression;
use dokime_protocol::model::ExpressionSource;
use dokime_protocol::model::FieldReference;
use dokime_protocol::model::FilterOperator;
use dokime_protocol::model::PlotFilter;

use dokime_protocol::model::data_expression;
use dokime_protocol::model::data_expression::Kind;
use dokime_protocol::model::origin;
use dokime_protocol::model::transform_expression;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

type Source = (bool, String);
type Binding = (Source, Option<String>);

/* === Structs === */

#[derive(Clone)]
pub(crate) struct Projection {
    pub cut: ExecutionCut,
    pub stream: String,
    pub fields: BTreeMap<String, DataExpression>,
    pub filters: Vec<PlotFilter>,
    pub grouping: Option<DataExpression>,
    pub group: Option<ScalarValue>,
}

pub(crate) struct Evaluation<'a> {
    store: &'a Store,
    cut: &'a ExecutionCut,
    source: Source,
    attached: BTreeMap<Binding, String>,
    intervals: BTreeMap<(String, String), String>,
    aggregates: RefCell<BTreeMap<Vec<u8>, ScalarValue>>,
    parameters: RefCell<BTreeMap<String, ScalarValue>>,
}

struct RetainedTable {
    table: Table,
    reader: TableReader,
    at: StorageCursor,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Projection {
    pub(crate) fn source(&self) -> Result<Source> {
        if !self.stream.is_empty() {
            return Ok((false, self.stream.clone()));
        }
        self.fields
            .values()
            .chain(self.grouping.iter())
            .chain(self.filters.iter().filter_map(|filter| filter.expression.as_ref()))
            .find_map(plot_selection::source)
            .ok_or(Error::Declaration("Render Plot: Bind at Least One Stored Stream or Record Expression".into()))
    }
}

impl Store {
    /// The Position Through Which a Live Projected Field's Rows Are Settled After `after`: a Sampled Stream's Later
    /// Rows Could Still Change Any Row From Its Latest Saved Row On, or Past the Window's End. None When a Fold Cannot
    /// Follow the Field: a Group, Another Source Joined Unsampled, Record Intervals or Aggregates.
    pub(crate) fn settled(&self, plan: &Projection, window: NumericWindow<'_>, after: u64) -> Result<Option<u64>> {
        let reference = reference(window.stream, window.field, false);
        let expression = plan.fields.get(window.field).unwrap_or(&reference);
        let inputs = iter::once(expression).chain(plan.filters.iter().filter_map(|filter| filter.expression.as_ref()));
        let (source, mut sources) = (plan.source()?, BTreeMap::<Binding, BTreeSet<String>>::new());
        for input in inputs {
            if plan.grouping.is_some() || !foldable(input) {
                return Ok(None);
            }
            collect(input, &mut sources, 0)?;
        }
        let mut horizon = window.end_ns;
        for (binding, _) in sources {
            match binding {
                (base, None) if base == source => (),
                ((false, stream), Some(field)) if !field.is_empty() && stream != plan.stream => {
                    let bounds = match self.live_bounds(window.execution, &stream, &field, window.through)? {
                        Some(bounds) => bounds,
                        None => self.numeric_bounds(window.execution, &stream, &field, window.through)?,
                    };
                    horizon = horizon.min(bounds.map_or(i64::MIN, |(_, last)| last.saturating_sub(1)));
                }
                _ => return Ok(None),
            }
        }
        let mut settled = window.through;
        let selection = BatchSelection {
            after,
            end_ns: i64::MAX,
            ..BatchSelection::from(window)
        };
        self.source_batches(&plan.cut, &source, selection, &[], |batch| {
            let times = storage_column::<TimestampNanosecondArray>(&batch, "source_time")?.values();
            for (time, position) in times.iter().zip(storage_column::<UInt64Array>(&batch, "position")?.values()) {
                if *time > horizon {
                    settled = settled.min(position.saturating_sub(1));
                }
            }
            Ok(true)
        })?;
        Ok(Some(settled))
    }

    /// The Value the Execution's Case Gives a Parameter; Null for an Optional One It Leaves Empty.
    fn parameter(&self, cut: &ExecutionCut, key: &str) -> Result<ScalarValue> {
        let Some(origin::Kind::PluginRun(run)) = cut.execution.origin.as_ref().and_then(|o| o.kind.as_ref()) else {
            return Err(Error::Declaration("Evaluate Expression: Select Parameters from a PluginRun Origin".into()));
        };
        match run.test_case.as_ref().and_then(|case| case.parameters.get(key)) {
            Some(value) => match &value.kind {
                Some(dokime_protocol::model::value::Kind::File(file)) => Ok(ScalarValue::Text(file.name.clone())),
                _ => scalar::from_wire(value),
            },
            None if self.frozen_catalog(&cut.execution.catalog)?.parameter(cut.execution.template(), key).is_some() => {
                Ok(ScalarValue::Null)
            }
            None => Err(Error::Declaration(format!("Evaluate Expression: Declare the Parameter {key} on the Template").into())),
        }
    }

    pub(crate) fn constant_expression(&self, cut: &ExecutionCut, expression: &DataExpression) -> Result<ScalarValue> {
        let evaluation = Evaluation {
            store: self,
            cut,
            source: (false, String::new()),
            attached: BTreeMap::new(),
            intervals: BTreeMap::new(),
            aggregates: RefCell::new(BTreeMap::new()),
            parameters: RefCell::new(BTreeMap::new()),
        };
        let batch = RecordBatch::try_from_iter(vec![("constant", Arc::new(UInt64Array::from(vec![0])) as ArrayRef)])?;
        evaluation.value(expression, &batch, 0, 0)
    }
    pub(crate) fn evaluated_batches(
        &self, window: NumericWindow<'_>, fields: &[String], mut read: impl FnMut(RecordBatch) -> Result<bool>,
    ) -> Result<()> {
        let projection = self.projection.lock().map_err(|_| Error::Data("restart after the plot projection lock failed"))?.clone();
        let Some(plan) = projection.filter(|p| p.cut.execution.identifier == window.execution && p.stream == window.stream) else {
            return self.read_batches(BatchSelection::from(window), fields, read);
        };
        if plan.filters.is_empty() && plan.group.is_none() && !fields.iter().any(|field| plan.fields.contains_key(field)) {
            return self.read_batches(BatchSelection::from(window), fields, read);
        }
        let expressions = fields
            .iter()
            .map(|field| plan.fields.get(field).cloned().unwrap_or_else(|| reference(window.stream, field, false)))
            .collect::<Vec<_>>();
        let mut inputs = expressions.clone();
        inputs.extend(plan.filters.iter().filter_map(|f| f.expression.clone()));
        inputs.extend(plan.grouping.clone());
        let source = plan.source()?;
        self.evaluate(&plan.cut, source, BatchSelection::from(window), &inputs, |evaluation, batch| {
            let mut columns = Vec::new();
            for (field, expression) in fields.iter().zip(&expressions) {
                let values = (0..batch.num_rows()).map(|row| evaluation.value(expression, &batch, row, 0)).collect::<Result<Vec<_>>>()?;
                columns.push((Arc::new(Field::new(field, values_type(&values), true)), values_array(&values)?));
            }
            let mut keep = Vec::with_capacity(batch.num_rows());
            for row in 0..batch.num_rows() {
                let mut selected = true;
                for filter in &plan.filters {
                    selected &= evaluation.filter(filter, &batch, row)?;
                }
                if let (Some(grouping), Some(group)) = (&plan.grouping, &plan.group) {
                    selected &= evaluation
                        .value(grouping, &batch, row, 0)?
                        .compare(group)
                        .map_err(|e| Error::Declaration(e.to_string().into()))?
                        .is_eq();
                }
                keep.push(Some(selected));
            }
            let values =
                if columns.is_empty() { StructArray::new_empty_fields(batch.num_rows(), None) } else { StructArray::from(columns) };
            let output =
                RecordBatch::try_from_iter(vec![("_storage", batch.column(0).clone()), ("payload", Arc::new(values) as ArrayRef)])?;
            let output = filter_record_batch(&output, &BooleanArray::from(keep))?;
            if output.num_rows() == 0 { Ok(true) } else { read(output) }
        })
    }

    pub(crate) fn evaluate(
        &self, cut: &ExecutionCut, source: Source, selection: BatchSelection<'_>, expressions: &[DataExpression],
        mut read: impl FnMut(&Evaluation<'_>, RecordBatch) -> Result<bool>,
    ) -> Result<()> {
        let mut sources = BTreeMap::<Binding, BTreeSet<String>>::new();
        sources.entry((source.clone(), None)).or_default();
        for expression in expressions {
            expression.validate().map_err(|cause| Error::Declaration(cause.into()))?;
            collect(expression, &mut sources, 0)?;
        }
        let fields = sources.remove(&(source.clone(), None)).unwrap_or_default().into_iter().collect::<Vec<_>>();
        let mut evaluation = Evaluation {
            store: self,
            cut,
            source: source.clone(),
            attached: BTreeMap::new(),
            intervals: BTreeMap::new(),
            aggregates: RefCell::new(BTreeMap::new()),
            parameters: RefCell::new(BTreeMap::new()),
        };
        let mut intervals = BTreeSet::new();
        for expression in expressions {
            collect_intervals(expression, &mut intervals);
        }
        if sources.is_empty() && intervals.is_empty() {
            return self.source_batches(cut, &source, selection, &fields, |batch| read(&evaluation, batch));
        }
        let mut base = self.source_table(cut, &source, selection, &fields)?;
        for ((other, field), fields) in sources {
            let fields = fields.into_iter().collect::<Vec<_>>();
            let right = match field.as_deref() {
                // A Stream Sampled at Records Is Read Only From the First Base Instant's Row Through the Last.
                Some(present) => self.sampled_table(cut, &other, &base, selection.through, &fields, present)?,
                None => self.windowed_table(cut, &other, selection, &fields)?,
            };
            let name = format!("_joined{}", evaluation.attached.len());
            base = align(self, cut, &base, &right, &name)?;
            evaluation.attached.insert((other, field), name);
        }
        for (current, previous) in intervals {
            let current_table = self.source_table(
                cut,
                &(true, current.clone()),
                BatchSelection {
                    after: 0,
                    start_ns: i64::MIN,
                    ..selection
                },
                &[],
            )?;
            let previous_table = self.source_table(
                cut,
                &(true, previous.clone()),
                BatchSelection {
                    after: 0,
                    start_ns: i64::MIN,
                    ..selection
                },
                &[],
            )?;
            let paired = align(self, cut, &current_table, &previous_table, "_previous")?;
            let value_fields = Fields::from(vec![Field::new("elapsed", DataType::Float64, true)]);
            let schema = Arc::new(Schema::new(vec![
                current_table.schema().field(0).clone(),
                Field::new("payload", DataType::Struct(value_fields.clone()), false),
            ]));
            let mut output = TableWriter::new(schema.clone())?;
            let mut reader = paired.reader()?;
            while let Some(batch) = reader.next(&mut || Ok(()))? {
                let current_times = (FieldPath {
                    fields: vec!["_storage".into(), "source_time".into()],
                })
                .array(&batch)?;
                let current_times = current_times.as_any().downcast_ref::<TimestampNanosecondArray>().unwrap();
                let previous_times = FieldPath {
                    fields: vec!["_previous".into(), "_storage".into(), "source_time".into()],
                };
                let values = (0..batch.num_rows())
                    .map(|row| {
                        Ok(match previous_times.value(&batch, row)? {
                            ScalarValue::Datetime(previous) => Some((current_times.value(row) as i128 - previous) as f64 / 1e9),
                            _ => None,
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                let values = StructArray::new(value_fields.clone(), vec![Arc::new(Float64Array::from(values))], None);
                output.push(&RecordBatch::try_new(schema.clone(), vec![batch.column(0).clone(), Arc::new(values)])?, &mut || Ok(()))?;
            }
            let name = format!("_interval{}", evaluation.intervals.len());
            base = align(self, cut, &base, &output.finish()?, &name)?;
            evaluation.intervals.insert((current, previous), name);
        }
        let mut reader = base.reader()?;
        while let Some(batch) = reader.next(&mut || Ok(()))? {
            self.check_read()?;
            if !read(&evaluation, batch)? {
                break;
            }
        }
        Ok(())
    }

    fn source_table(&self, cut: &ExecutionCut, source: &Source, selection: BatchSelection<'_>, fields: &[String]) -> Result<Table> {
        let mut writer = None;
        self.source_batches(cut, source, selection, fields, |batch| {
            if writer.is_none() {
                writer = Some(TableWriter::new(batch.schema())?);
            }
            writer.as_mut().unwrap().push(&batch, &mut || Ok(()))?;
            Ok(true)
        })?;
        let table = match writer {
            Some(writer) => writer.finish()?,
            None => {
                let codec = self.source_codec(cut, source)?;
                TableWriter::new(codec.batch(&[])?.schema())?.finish()?
            }
        };
        let keys = ["source_time", "position"]
            .iter()
            .map(|name| SortKey {
                field: FieldPath {
                    fields: vec!["_storage".into(), (*name).into()],
                },
                descending: false,
                nulls_first: false,
            })
            .collect();
        Ok(table.transform(&Transform::Sort(Sort { keys }), &mut || Ok(()))?)
    }
    /// A Joined Source's Rows Within the Selection's Window, After Its Last Row Before the Window, Which Is All an
    /// At-or-Before Join of the Window Can Pair; a Stream's Earlier History Is Never Read.
    fn windowed_table(&self, cut: &ExecutionCut, source: &Source, selection: BatchSelection<'_>, fields: &[String]) -> Result<Table> {
        let whole = BatchSelection {
            after: 0,
            start_ns: i64::MIN,
            ..selection
        };
        if source.0 || selection.start_ns == i64::MIN {
            return self.source_table(cut, source, whole, fields);
        }
        let mut found = None::<(i64, u64, RecordBatch)>;
        self.ordered_batches(
            BatchSelection {
                execution: &cut.execution.identifier,
                stream: &source.1,
                end_ns: selection.start_ns - 1,
                ..whole
            },
            fields,
            true,
            |batch| {
                let times = storage_column::<TimestampNanosecondArray>(&batch, "source_time")?;
                let positions = storage_column::<UInt64Array>(&batch, "position")?;
                for row in 0..batch.num_rows() {
                    let key = (times.value(row), positions.value(row));
                    if found.as_ref().is_none_or(|(time, position, _)| key > (*time, *position)) {
                        found = Some((key.0, key.1, batch.slice(row, 1)));
                    }
                }
                // Only a Chunk Reaching the Row Found Can Hold a Later One.
                Ok(found.as_ref().map_or(i64::MIN, |(time, ..)| *time))
            },
        )?;
        let window = self.source_table(cut, source, BatchSelection { after: 0, ..selection }, fields)?;
        let Some((.., row)) = found else { return Ok(window) };
        let mut writer = TableWriter::new(window.schema())?;
        writer.push(&row, &mut || Ok(()))?;
        let mut reader = window.reader()?;
        while let Some(batch) = reader.next(&mut || Ok(()))? {
            writer.push(&batch, &mut || Ok(()))?;
        }
        Ok(writer.finish()?)
    }
    /// A Stream's Last Row Holding `present` at or Before Each Instant of `base`, in Time Order.
    ///
    /// Each distinct instant seeks back through the chunks that can reach it and stops at the first chunk ending before
    /// the row found, so the chunks listed and read follow the instants, not the stream's history.
    fn sampled_table(
        &self, cut: &ExecutionCut, source: &Source, base: &Table, through: u64, fields: &[String], present: &str,
    ) -> Result<Table> {
        let present = FieldPath::from(format!("payload.{}", self.source_field(cut, source, present)?).as_str());
        let mut instants = BTreeSet::new();
        let mut reader = base.reader()?;
        while let Some(batch) = reader.next(&mut || Ok(()))? {
            instants.extend(storage_column::<TimestampNanosecondArray>(&batch, "source_time")?.values().iter().copied());
        }
        let instants = instants.into_iter().collect::<Vec<_>>();
        let selection = BatchSelection {
            execution: &cut.execution.identifier,
            stream: &source.1,
            after: 0,
            through,
            start_ns: i64::MIN,
            end_ns: i64::MAX,
        };
        let rows = self.rows_at(selection, fields, &instants, &|batch, row| {
            Ok(!matches!(present.value(batch, row)?, ScalarValue::Missing | ScalarValue::Null))
        })?;
        let mut writer = None;
        for row in rows {
            if writer.is_none() {
                writer = Some(TableWriter::new(row.schema())?);
            }
            writer.as_mut().unwrap().push(&row, &mut || Ok(()))?;
        }
        Ok(match writer {
            Some(writer) => writer.finish()?,
            None => TableWriter::new(self.source_codec(cut, source)?.batch(&[])?.schema())?.finish()?,
        })
    }
    fn source_field(&self, cut: &ExecutionCut, source: &Source, field: &str) -> Result<String> {
        if !field.is_empty() {
            return Ok(field.to_owned());
        }
        let codec = self.source_codec(cut, source)?;
        let fields = codec.descriptor.fields().collect::<Vec<_>>();
        if fields.len() != 1 {
            return Err(Error::Declaration("Evaluate Expression: Name a Scalar Field in This Row".into()));
        }
        Ok(fields[0].name().to_owned())
    }
    pub(crate) fn source_codec(&self, cut: &ExecutionCut, source: &Source) -> Result<Codec> {
        if !source.0 {
            return Ok(self.codec(&*self.reader()?, &cut.execution.identifier, &source.1)?.as_ref().clone());
        }
        let catalog = self.frozen_catalog(&cut.execution.catalog)?;
        let message = catalog
            .message(ExpressionSource::Record(&source.1))
            .ok_or_else(|| Error::Declaration(format!("Query Evidence: Declare Source {}", source.1).into()))?;
        let pool = catalog
            .pool
            .as_ref()
            .ok_or(Error::Data("restore frozen descriptors"))?
            .as_ref()
            .map_err(|_| Error::Data("restore valid frozen descriptors"))?;
        Codec::new(pool.get_message_by_name(message).ok_or(Error::Data("restore the source row descriptor"))?)
    }
    /// Every Row of One Record Type (`record`) or Stream of an Execution, Batch by Batch, in the Layout Plots Read.
    pub fn source_rows(&self, cut: &ExecutionCut, record: bool, source: &str, read: impl FnMut(RecordBatch) -> Result<bool>) -> Result<()> {
        let selection = BatchSelection {
            execution: &cut.execution.identifier,
            stream: source,
            after: 0,
            through: i64::MAX as u64,
            start_ns: i64::MIN,
            end_ns: i64::MAX,
        };
        self.source_batches(cut, &(record, source.into()), selection, &[], read)
    }
    pub(crate) fn source_batches(
        &self, cut: &ExecutionCut, source: &Source, selection: BatchSelection<'_>, fields: &[String],
        mut read: impl FnMut(RecordBatch) -> Result<bool>,
    ) -> Result<()> {
        let BatchSelection {
            after,
            through,
            start_ns: start,
            end_ns: end,
            ..
        } = selection;
        if !source.0 {
            return self.read_batches(
                BatchSelection {
                    execution: &cut.execution.identifier,
                    stream: &source.1,
                    after,
                    through,
                    start_ns: start,
                    end_ns: end,
                },
                fields,
                read,
            );
        }
        let codec = self.source_codec(cut, source)?;
        let mut cursor = after;
        loop {
            let kind = format!("record:{}", source.1);
            let selection = records::Selection {
                execution: &cut.execution.identifier,
                kinds: &[kind.as_str()],
                after: cursor,
                through: through.min(i64::MAX as u64),
                limit: Some(self.storage_settings().flush_rows.get()),
                latest: false,
            };
            let page = records::read(&*self.reader()?, &selection)?;
            if page.is_empty() {
                break;
            }
            let mut rows = Vec::new();
            for evidence in page {
                cursor = evidence.position;
                if evidence.source_ns < start || evidence.source_ns > end {
                    continue;
                }
                let record = RecordsAppendRequest::decode(evidence.payload.as_slice())?;
                rows.push(Sample {
                    position: evidence.position,
                    source_ns: evidence.source_ns,
                    receipt_ns: evidence.receipt_ns,
                    sequence: 0,
                    stream: source.1.clone(),
                    row: record.payload,
                });
            }
            if !rows.is_empty() && !read(codec.batch(&rows)?)? {
                break;
            }
        }
        Ok(())
    }
}
impl Evaluation<'_> {
    pub(crate) fn value(&self, expression: &DataExpression, batch: &RecordBatch, row: usize, depth: usize) -> Result<ScalarValue> {
        self.bound_value(expression, batch, row, depth, None)
    }
    fn bound_value(
        &self, expression: &DataExpression, batch: &RecordBatch, row: usize, depth: usize, binding: Option<&str>,
    ) -> Result<ScalarValue> {
        if depth > 32 {
            return Err(Error::Declaration("Evaluate Expression: Simplify Expression Nesting".into()));
        }
        Ok(match expression.kind.as_ref() {
            Some(Kind::Stream(reference)) => self.field(reference, false, batch, row, binding)?,
            Some(Kind::Record(reference)) => self.field(reference, true, batch, row, None)?,
            Some(Kind::Literal(value)) => scalar::from_wire(value)?,
            Some(Kind::Parameter(key) | Kind::Dimension(key)) => {
                if let Some(value) = self.parameters.borrow().get(key) {
                    return Ok(value.clone());
                }
                let value = self.store.parameter(self.cut, key)?;
                self.parameters.borrow_mut().insert(key.clone(), value.clone());
                value
            }
            Some(Kind::Transform(transform)) => {
                let input =
                    transform.input.as_deref().ok_or(Error::Declaration("Evaluate Expression: Supply the Transform Input".into()))?;
                match transform.kind.as_ref() {
                    Some(transform_expression::Kind::Detail(field)) => {
                        if let Some(at) = input.at_record() {
                            let sampled = self.value(input, batch, row, depth + 1)?;
                            if matches!(sampled, ScalarValue::Missing | ScalarValue::Null) {
                                return Ok(sampled);
                            }
                            return self.field(
                                &FieldReference {
                                    identifier: at.record_type.clone(),
                                    field: field.clone(),
                                },
                                true,
                                batch,
                                row,
                                None,
                            );
                        }
                        let mut input = input.clone();
                        let reference = match input.kind.as_mut() {
                            Some(Kind::Stream(r) | Kind::Record(r)) => r,
                            _ => return Err(Error::Declaration("Evaluate Expression: Select a Message Field for Detail".into())),
                        };
                        reference.field = if reference.field.is_empty() { field.clone() } else { format!("{}.{}", reference.field, field) };
                        self.bound_value(&input, batch, row, depth + 1, binding)?
                    }
                    Some(transform_expression::Kind::PerCase(true)) => self.value(input, batch, row, depth + 1)?,
                    Some(transform_expression::Kind::At(at)) => {
                        let reference = telemetry_field(input)?;
                        // A Sample Older Than the Tolerance Reads Like a Record Without an Earlier Sample.
                        if let Some(within_s) = at.within_s
                            && self.sampled_age(&reference, batch, row)?.is_none_or(|age| age as f64 > (within_s * 1e9).round())
                        {
                            return Ok(ScalarValue::Null);
                        }
                        self.bound_value(input, batch, row, depth + 1, Some(&reference.field))?
                    }
                    Some(transform_expression::Kind::TimeBetween(previous)) => {
                        let Some(Kind::Record(current)) = input.kind.as_ref() else {
                            return Err(Error::Declaration("Evaluate Expression: Select Record Occurrences for Time Between".into()));
                        };
                        let name = self
                            .intervals
                            .get(&(current.identifier.clone(), previous.clone()))
                            .ok_or(Error::Declaration("Evaluate Expression: Bind the Record Interval".into()))?;
                        (FieldPath {
                            fields: vec![name.clone(), "payload".into(), "elapsed".into()],
                        })
                        .value(batch, row)?
                    }
                    _ => return Err(Error::Declaration("Evaluate Expression: Select a Declared Transform".into())),
                }
            }
            Some(Kind::Aggregate(aggregate)) => {
                let input =
                    aggregate.input.as_deref().ok_or(Error::Declaration("Evaluate Expression: Supply the Aggregate Input".into()))?;
                let key = expression.encode_to_vec();
                if let Some(value) = self.aggregates.borrow().get(&key) {
                    return Ok(value.clone());
                }
                let value = self.store.reduce_expression(
                    self.cut,
                    input,
                    &[],
                    Aggregate::try_from(aggregate.kind)
                        .map_err(|_| Error::Declaration("Evaluate Expression: Select a Declared Reducer".into()))?,
                    aggregate.percentile,
                )?;
                self.aggregates.borrow_mut().insert(key, value.clone());
                value
            }
            Some(Kind::Arithmetic(arithmetic)) => {
                let operand = |side: &Option<Box<DataExpression>>| {
                    let side = side.as_deref().ok_or(Error::Declaration("Evaluate Expression: Supply Both Arithmetic Operands".into()))?;
                    self.bound_value(side, batch, row, depth + 1, binding)
                };
                let (left, right) = (operand(&arithmetic.left)?, operand(&arithmetic.right)?);
                if matches!(left, ScalarValue::Missing | ScalarValue::Null) {
                    return Ok(left);
                }
                if matches!(right, ScalarValue::Missing | ScalarValue::Null) {
                    return Ok(right);
                }
                let number =
                    |value| scalar::number(value).ok_or(Error::Declaration("Arithmetic Expression: Select Numeric Operands".into()));
                let (left, right) = (number(&left)?, number(&right)?);
                let number = match ArithmeticOperator::try_from(arithmetic.operator) {
                    Ok(ArithmeticOperator::Add) => left + right,
                    Ok(ArithmeticOperator::Subtract) => left - right,
                    Ok(ArithmeticOperator::Multiply) => left * right,
                    Ok(ArithmeticOperator::Divide) => left / right,
                    _ => return Err(Error::Declaration("Evaluate Expression: Select an Arithmetic Operator".into())),
                };
                // Division by Zero and an Overflowing Result Are a Missing Value.
                if number.is_finite() { ScalarValue::Float(number) } else { ScalarValue::Null }
            }
            _ => return Err(Error::Declaration("Evaluate Expression: Select an Expression".into())),
        })
    }
    /// Nanoseconds From the Sample Joined for `reference` to the Row It Was Joined to; None When No Sample Precedes It.
    fn sampled_age(&self, reference: &FieldReference, batch: &RecordBatch, row: usize) -> Result<Option<i128>> {
        let binding = ((false, reference.identifier.clone()), Some(reference.field.clone()));
        let joined = self.attached.get(&binding).ok_or(Error::Declaration("Evaluate Expression: Bind the Expression Source".into()))?;
        let sampled = FieldPath {
            fields: vec![joined.clone(), "_storage".into(), "source_time".into()],
        };
        let time = storage_column::<TimestampNanosecondArray>(batch, "source_time")?.value(row);
        Ok(match sampled.value(batch, row)? {
            ScalarValue::Datetime(sampled) => Some(i128::from(time) - sampled),
            _ => None,
        })
    }
    fn field(
        &self, reference: &FieldReference, record: bool, batch: &RecordBatch, row: usize, binding: Option<&str>,
    ) -> Result<ScalarValue> {
        let source = (record, reference.identifier.clone());
        let field = self.store.source_field(self.cut, &source, &reference.field)?;
        let mut path = if source == self.source && binding.is_none() {
            Vec::new()
        } else {
            vec![
                self.attached
                    .get(&(source, binding.map(str::to_owned)))
                    .ok_or(Error::Declaration("Evaluate Expression: Bind the Expression Source".into()))?
                    .clone(),
            ]
        };
        path.push("payload".into());
        path.extend(field.split('.').map(str::to_owned));
        Ok(FieldPath { fields: path }.value(batch, row)?)
    }
    pub(crate) fn filter(&self, filter: &PlotFilter, batch: &RecordBatch, row: usize) -> Result<bool> {
        let expression =
            filter.expression.as_ref().ok_or(Error::Declaration("Evaluate Expression: Supply the Filter Expression".into()))?;
        let left = self.value(expression, batch, row, 0)?;
        let operator =
            FilterOperator::try_from(filter.operator).map_err(|_| Error::Declaration("Evaluate Expression: Select a Comparison".into()))?;
        if operator == FilterOperator::Exists {
            return Ok(!matches!(left, ScalarValue::Missing | ScalarValue::Null));
        }
        if matches!(left, ScalarValue::Missing | ScalarValue::Null) {
            return Ok(false);
        }
        let right =
            scalar::from_wire(filter.value.as_ref().ok_or(Error::Declaration("Evaluate Expression: Supply the Comparison Value".into()))?)?;
        if operator == FilterOperator::Contains {
            return Ok(scalar::text(&left).contains(&scalar::text(&right)));
        }
        let order = left.compare(&right).map_err(|e| Error::Declaration(e.to_string().into()))?;
        Ok(match operator {
            FilterOperator::Eq => order.is_eq(),
            FilterOperator::Ne => !order.is_eq(),
            FilterOperator::Gt => order.is_gt(),
            FilterOperator::Ge => !order.is_lt(),
            FilterOperator::Lt => order.is_lt(),
            FilterOperator::Le => !order.is_gt(),
            _ => false,
        })
    }
}
impl<'a> From<NumericWindow<'a>> for BatchSelection<'a> {
    fn from(window: NumericWindow<'a>) -> Self {
        Self {
            execution: window.execution,
            stream: window.stream,
            after: window.after,
            through: window.through,
            start_ns: window.start_ns,
            end_ns: window.end_ns,
        }
    }
}

impl BatchReader for RetainedTable {
    fn schema(&self) -> SchemaRef {
        self.table.schema()
    }
    fn at(&self) -> &StorageCursor {
        &self.at
    }
    fn next(&mut self) -> QueryFuture<'_, BatchPage> {
        Box::pin(async move {
            let batch = self.reader.next(&mut || Ok(()))?;
            let complete = batch.is_none();
            let batch = batch.unwrap_or_else(|| RecordBatch::new_empty(self.table.schema()));
            Ok(BatchPage { batch, complete })
        })
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn align(store: &Store, cut: &ExecutionCut, base: &Table, right: &Table, name: &str) -> Result<Table> {
    let settings = store.storage_settings();
    let history = StoreHistory {
        store: Identifier::new(store.identity()).map_err(|error| Error::Invalid(error.to_string()))?,
        epoch: Identifier::new(&cut.execution.identifier).map_err(|error| Error::Invalid(error.to_string()))?,
    };
    let at = StorageCursor { history, sequence: cut.frontier };
    let left = RetainedTable {
        table: base.clone(),
        reader: base.reader()?,
        at: at.clone(),
    };
    let right_input = RetainedTable {
        table: right.clone(),
        reader: right.reader()?,
        at,
    };
    let schema = SchemaKey {
        id: Identifier::new(name).map_err(|error| Error::Invalid(error.to_string()))?,
        version: NonZeroU32::MIN,
        payload_encoding: PayloadEncoding::PostcardV1,
    };
    let plan = TimeMerge {
        source: query::Source::Stream(StreamSelection {
            schema,
            scope: None,
            item: None,
            stream: None,
            source_start: None,
            source_end: None,
            after: 0,
        }),
        primary_time: FieldPath::from("_storage.source_time"),
        secondary_time: FieldPath::from("_storage.source_time"),
        mode: TimeMergeMode::AtOrBefore,
        work: ReadLimits {
            rows: settings.flush_rows,
            bytes: settings.query_bytes,
        },
    };
    let mut merged = TimeMergeReader::new(Box::new(left), Box::new(right_input), plan, settings.flush_rows)?;
    let mut fields = base.schema().fields().to_vec();
    fields.push(Arc::new(Field::new(name, DataType::Struct(right.schema().fields().clone()), true)));
    let output_schema = Arc::new(Schema::new(fields));
    let mut output = TableWriter::new(output_schema.clone())?;
    loop {
        store.check_read()?;
        // Both Retained Table Readers Complete Their File Read Within One Poll.
        let mut next = merged.next();
        let mut context = Context::from_waker(Waker::noop());
        let page = match next.as_mut().poll(&mut context) {
            Poll::Ready(page) => page?,
            Poll::Pending => return Err(Error::Data("Merge Retained Tables: The Local Reader Must Complete Its Read")),
        };
        let left = page.batch.column(0).as_any().downcast_ref::<StructArray>().ok_or(Error::Corrupt("merged primary is not a struct"))?;
        let mut columns = left.columns().to_vec();
        columns.push(page.batch.column(1).clone());
        let joined = RecordBatch::try_new(output_schema.clone(), columns)?;
        output.push(&joined, &mut || Ok(()))?;
        if page.complete {
            break;
        }
    }
    Ok(output.finish()?)
}
/// Whether Each Row's Value Depends Only on Its Own Row and Rows Sampled at Its Instant.
fn foldable(expression: &DataExpression) -> bool {
    match expression.kind.as_ref() {
        Some(Kind::Stream(_) | Kind::Record(_)) => true,
        Some(Kind::Transform(t)) => {
            use transform_expression::Kind::{At, Detail};
            matches!(t.kind, Some(At(_) | Detail(_))) && t.input.as_deref().is_none_or(foldable)
        }
        // A Whole-Run Aggregate Operand Moves as the Run Grows, so Only Literal and Parameter Operands Fold.
        Some(Kind::Arithmetic(_)) => {
            expression.operands().all(|operand| {
                matches!(operand.kind, Some(Kind::Literal(_) | Kind::Parameter(_) | Kind::Dimension(_))) || foldable(operand)
            }) && expression.operands().any(foldable)
        }
        _ => false,
    }
}
fn collect_intervals(expression: &DataExpression, pairs: &mut BTreeSet<(String, String)>) {
    match expression.kind.as_ref() {
        Some(data_expression::Kind::Transform(t)) => {
            if let Some(input) = t.input.as_deref() {
                if let (Some(transform_expression::Kind::TimeBetween(previous)), Some(data_expression::Kind::Record(current))) =
                    (&t.kind, &input.kind)
                {
                    pairs.insert((current.identifier.clone(), previous.clone()));
                }
                collect_intervals(input, pairs);
            }
        }
        Some(data_expression::Kind::Aggregate(_) | data_expression::Kind::Arithmetic(_)) => {
            for operand in expression.operands() {
                collect_intervals(operand, pairs);
            }
        }
        _ => (),
    }
}
/// One Column of a Sample Batch's Storage Metadata.
fn storage_column<'a, T: Array + 'static>(batch: &'a RecordBatch, name: &str) -> Result<&'a T> {
    batch
        .column(0)
        .as_any()
        .downcast_ref::<StructArray>()
        .and_then(|storage| storage.column_by_name(name)?.as_any().downcast_ref::<T>())
        .ok_or(Error::Corrupt("sample metadata layout differs"))
}
pub(crate) fn reference(source: &str, field: &str, record: bool) -> DataExpression {
    let reference = FieldReference {
        identifier: source.into(),
        field: field.into(),
    };
    DataExpression {
        kind: Some(if record { data_expression::Kind::Record(reference) } else { data_expression::Kind::Stream(reference) }),
        ..Default::default()
    }
}
fn telemetry_field(expression: &DataExpression) -> Result<FieldReference> {
    match expression.kind.as_ref() {
        Some(data_expression::Kind::Stream(reference)) => Ok(reference.clone()),
        Some(data_expression::Kind::Transform(transform)) => {
            let mut reference = telemetry_field(
                transform.input.as_deref().ok_or(Error::Declaration("Evaluate Expression: Supply the Transform Input".into()))?,
            )?;
            if let Some(transform_expression::Kind::Detail(field)) = &transform.kind {
                reference.field = if reference.field.is_empty() { field.clone() } else { format!("{}.{field}", reference.field) };
            }
            Ok(reference)
        }
        _ => Err(Error::Declaration("Evaluate Expression: Apply at to a Telemetry Source".into())),
    }
}
fn collect(expression: &DataExpression, sources: &mut BTreeMap<Binding, BTreeSet<String>>, depth: usize) -> Result<()> {
    if depth > 32 {
        return Err(Error::Declaration("Evaluate Expression: Simplify Expression Nesting".into()));
    }
    match expression.kind.as_ref() {
        Some(Kind::Stream(r)) => {
            sources.entry(((false, r.identifier.clone()), None)).or_default().insert(r.field.clone());
        }
        Some(Kind::Record(r)) => {
            sources.entry(((true, r.identifier.clone()), None)).or_default().insert(r.field.clone());
        }
        Some(Kind::Transform(t)) => {
            if let Some(transform_expression::Kind::At(at)) = &t.kind {
                sources.entry(((true, at.record_type.clone()), None)).or_default();
                let reference = telemetry_field(
                    t.input.as_deref().ok_or(Error::Declaration("Evaluate Expression: Supply the Transform Input".into()))?,
                )?;
                sources.entry(((false, reference.identifier), Some(reference.field.clone()))).or_default().insert(reference.field);
                return Ok(());
            }
            if let (Some(transform_expression::Kind::Detail(field)), Some(at)) =
                (&t.kind, t.input.as_deref().and_then(DataExpression::at_record))
            {
                sources.entry(((true, at.record_type.clone()), None)).or_default().insert(field.clone());
            }
            if let Some(transform_expression::Kind::TimeBetween(previous)) = &t.kind {
                sources.entry(((true, previous.clone()), None)).or_default();
            }
            if let Some(input) = t.input.as_deref() {
                collect(input, sources, depth + 1)?;
            }
        }
        Some(Kind::Arithmetic(_)) => {
            for operand in expression.operands() {
                collect(operand, sources, depth + 1)?;
            }
        }
        // An Aggregate Reduces Its Own Input Over the Whole Run, Outside the Plotted Rows.
        _ => (),
    }
    Ok(())
}
pub(crate) fn values_type(values: &[ScalarValue]) -> DataType {
    match values.iter().find(|v| !matches!(v, ScalarValue::Missing | ScalarValue::Null)) {
        Some(ScalarValue::Text(_)) => DataType::Utf8,
        Some(ScalarValue::Bool(_)) => DataType::Boolean,
        Some(ScalarValue::Signed(_)) => DataType::Int64,
        Some(ScalarValue::Unsigned(_)) => DataType::UInt64,
        _ => DataType::Float64,
    }
}
pub(crate) fn values_array(values: &[ScalarValue]) -> Result<ArrayRef> {
    Ok(match values_type(values) {
        DataType::Utf8 => Arc::new(StringArray::from(
            values.iter().map(|v| if let ScalarValue::Text(v) = v { Some(v.as_str()) } else { None }).collect::<Vec<_>>(),
        )),
        DataType::Boolean => Arc::new(BooleanArray::from(
            values.iter().map(|v| if let ScalarValue::Bool(v) = v { Some(*v) } else { None }).collect::<Vec<_>>(),
        )),
        DataType::Int64 => Arc::new(Int64Array::from(
            values.iter().map(|v| if let ScalarValue::Signed(v) = v { Some(*v) } else { None }).collect::<Vec<_>>(),
        )),
        DataType::UInt64 => Arc::new(UInt64Array::from(
            values.iter().map(|v| if let ScalarValue::Unsigned(v) = v { Some(*v) } else { None }).collect::<Vec<_>>(),
        )),
        _ => Arc::new(Float64Array::from(values.iter().map(scalar::number).collect::<Vec<_>>())),
    })
}
pub(crate) fn accumulator(kind: Aggregate, percentile: f64) -> Result<Accumulator> {
    let kind = match kind {
        Aggregate::Count => harmos_storage::Aggregate::Count,
        Aggregate::Sum => harmos_storage::Aggregate::Sum,
        Aggregate::Min => harmos_storage::Aggregate::Min,
        Aggregate::Max => harmos_storage::Aggregate::Max,
        Aggregate::Mean => harmos_storage::Aggregate::Mean,
        Aggregate::Stddev => harmos_storage::Aggregate::Std,
        Aggregate::Rms => harmos_storage::Aggregate::Rms,
        Aggregate::Median => harmos_storage::Aggregate::Median,
        Aggregate::Percentile if percentile.is_finite() && (0.0..=100.0).contains(&percentile) && percentile.fract() == 0.0 => {
            harmos_storage::Aggregate::Percentile(percentile as u8)
        }
        _ => {
            return Err(Error::Declaration(
                "Evaluate Expression: Select a Supported Aggregate and an Integer Percentile from 0 to 100".into(),
            ));
        }
    };
    Ok(Accumulator::new(Agg::Of(kind)))
}

/* === Tests === */
