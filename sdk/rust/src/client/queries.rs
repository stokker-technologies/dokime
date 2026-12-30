/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Fixed-Cut and Followed Typed Evidence Queries

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    collections::{HashSet, VecDeque},
    future::Future,
    marker::PhantomData,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

// Third Party Imports
use harmos_protocol::schema;
use prost::Message;
use prost_reflect::{DescriptorPool, DynamicMessage, MessageDescriptor};
use prost_types::{FileDescriptorSet, Timestamp};
use tokio::sync::OnceCell;
use tonic::Status;

// Local Imports
use super::reconnect::Reconnect;
use super::{
    EvidenceRecordsListOptions, EvidenceRecordsWatchOptions, EvidenceSamplesCountOptions, EvidenceSamplesListOptions,
    EvidenceSamplesWatchOptions, Execution, ExecutionDetail, ExecutionState, FrozenSchemaCache, TelemetrySample, Watching,
};
use crate::template::SelectedStep;
use crate::wire::host::evidence::{CapturedRecord, RecordsListResponse, SamplesListResponse};
use crate::wire::model::origin;
use crate::{CapturedRecordSelection, Error, EvidenceScope, Named, PageRequest, ReadCut, Record, Result, Row, Stream, payload};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

// One Watch Frame's Rows Beyond Those Already Followed, or None When the Host Asks for a Resynchronizing Reopen.
type Batch<R> = Option<Vec<(u64, R)>>;
type Opening<'a, R> = Pin<Box<dyn Future<Output = Result<Watching<Batch<R>>>> + Send + 'a>>;

/* === Structs === */

pub struct RecordRow<T> {
    pub identifier: String,
    pub ordinal: u64,
    pub timestamp: Option<Timestamp>,
    pub value: T,
}

pub struct SampleRow<T> {
    pub identifier: String,
    pub ordinal: u64,
    pub timestamp: Option<Timestamp>,
    pub received_at: Option<Timestamp>,
    pub stream: String,
    pub source: String,
    pub value: T,
}

pub struct Records<T: Record> {
    execution: Execution,
    selector: String,
    step: Option<String>,
    // The Frozen Step `step` Names, Read Once.
    selected: OnceCell<String>,
    marker: PhantomData<fn() -> T>,
}

pub struct Samples<T: Stream> {
    execution: Execution,
    selector: String,
    marker: PhantomData<fn() -> T>,
}

/// Each Captured Row Once and in Order, Then Each New Row as It Is Captured, Until the Execution Closes.
/// Dropped Connections and Watch Deadlines Reopen Within the Client's Reconnect Window Without Repeating a Row.
pub struct Follow<R> {
    execution: Execution,
    source: Box<dyn Source<R>>,
    watch: Option<Watching<Batch<R>>>,
    rows: VecDeque<R>,
    after: Option<u64>,
    final_pass: bool,
    ended: bool,
    reconnect: Reconnect,
}

struct RecordSource<T: Record> {
    records: Records<T>,
    decoder: Option<Arc<Decoder<T>>>,
}

struct SampleSource<T: Stream> {
    samples: Samples<T>,
    latest: Arc<AtomicBool>,
    decoder: Option<Arc<Decoder<T>>>,
}

struct Decoder<T: Row> {
    name: String,
    descriptor: MessageDescriptor,
    marker: PhantomData<fn() -> T>,
}

// One Query Owns Its First Durable Cut and Every Continuation at That Cut.
#[derive(Default)]
pub(crate) struct Paging {
    pub at: Option<ReadCut>,
    pub token: String,
    seen: HashSet<String>,
}

/* === Enums === */

/* === Traits === */

/// A Record or Stream, Selected by Its Declaration, as in `LoadPoint::record()`, or by a Name Decided at Run Time.
pub trait Selector<T> {
    fn selector(self) -> String;
}

// Opens One Watch Pass Whose Frames Carry Decoded Rows Beyond the Last One Followed.
trait Source<R>: Send {
    fn open(&mut self, after: Option<u64>) -> Opening<'_, R>;
}

/* === Implementations === */

impl Execution {
    pub fn records<T: Record>(&self, record: impl Selector<T>) -> Records<T> {
        Records {
            execution: self.clone(),
            selector: record.selector(),
            step: None,
            selected: OnceCell::new(),
            marker: PhantomData,
        }
    }

    pub fn samples<T: Stream>(&self, stream: impl Selector<T>) -> Samples<T> {
        Samples {
            execution: self.clone(),
            selector: stream.selector(),
            marker: PhantomData,
        }
    }
}

impl<T> Selector<T> for &str {
    fn selector(self) -> String {
        self.into()
    }
}

impl<T> Selector<T> for String {
    fn selector(self) -> String {
        self
    }
}

impl<T: Row> Selector<T> for Named<T> {
    fn selector(self) -> String {
        self.identifier().into()
    }
}

impl Paging {
    pub fn advance(&mut self, at: Option<ReadCut>, token: String) -> Result<bool> {
        if at.is_none() || (self.at.is_some() && self.at != at) {
            return Err(Error::Invalid("Read Page: Preserve the First Durable Cut".into()));
        }
        self.at = at;
        if token.is_empty() {
            return Ok(false);
        }
        if !self.seen.insert(token.clone()) {
            return Err(Error::Invalid("Read Page: Return a New Continuation Token".into()));
        }
        self.token = token;
        Ok(true)
    }
}

impl<T: Record> Records<T> {
    /// Keep what one step wrote, by its identifier within the case, as in `"channel_2"`.
    pub fn step(mut self, step: impl Into<String>) -> Self {
        self.step = Some(step.into());
        self
    }

    pub async fn count(&self) -> Result<u64> {
        let name = resolve(&self.execution.detail().await?, &self.selector)?;
        Ok(self.page(&name, None, PageRequest { page_size: 1, ..Default::default() }).await?.count)
    }

    pub async fn last(&self) -> Result<T> {
        let decoder = Decoder::<T>::new(&self.execution, &self.selector).await?;
        let page = self.page(&decoder.name, None, PageRequest { page_size: 1, ..Default::default() }).await?;
        let record = page.last.ok_or_else(|| Error::Invalid("Read Record: Capture a Value Before Reading It".into()))?;
        decoder.decode(&record.payload)
    }

    /// Every selected row, read into memory; `follow()` hands them over one at a time.
    pub async fn read(&self) -> Result<Vec<RecordRow<T>>> {
        let decoder = Decoder::<T>::new(&self.execution, &self.selector).await?;
        let mut paging = Paging::default();
        let mut rows = Vec::new();
        loop {
            let page = self
                .page(
                    &decoder.name,
                    paging.at.clone(),
                    PageRequest {
                        page_token: paging.token.clone(),
                        ..Default::default()
                    },
                )
                .await?;
            for record in page.records {
                rows.push(decoder.record(record)?);
            }
            if !paging.advance(page.resolved_at, page.next_page_token)? {
                break;
            }
        }
        Ok(rows)
    }

    pub fn follow(&self) -> Follow<RecordRow<T>> {
        let records = Records {
            execution: self.execution.clone(),
            selector: self.selector.clone(),
            step: self.step.clone(),
            selected: self.selected.clone(),
            marker: PhantomData,
        };
        Follow::new(&self.execution, "evidence.records.watch", RecordSource { records, decoder: None })
    }

    async fn page(&self, name: &str, at: Option<ReadCut>, page: PageRequest) -> Result<RecordsListResponse> {
        let client = &self.execution.client;
        client.ensure_open()?;
        Ok(client
            .resources
            .evidence
            .records
            .list_with(
                name,
                EvidenceRecordsListOptions {
                    selection: Some(self.selection().await?),
                    at,
                    page: Some(page),
                    context: client.context.clone(),
                    ..Default::default()
                },
            )
            .await?)
    }

    async fn selection(&self) -> Result<CapturedRecordSelection> {
        let step_id = match &self.step {
            Some(step) => Some(self.selected.get_or_try_init(|| self.frozen_step(step)).await?.clone()),
            None => None,
        };
        Ok(CapturedRecordSelection {
            scope: Some(EvidenceScope {
                execution_id: Some(self.execution.identifier().into()),
                step_id,
                ..Default::default()
            }),
            ..Default::default()
        })
    }

    async fn frozen_step(&self, step: &str) -> Result<String> {
        let detail = self.execution.detail().await?;
        let Some(origin::Kind::PluginRun(run)) = detail.origin.and_then(|origin| origin.kind) else {
            return Err(Error::Invalid(format!("Select Step {step}: Read an Execution a Plugin Ran")));
        };
        SelectedStep::Identifier(step.into()).resolve(&run.test_case.unwrap_or_default(), &run.template, None)
    }
}

impl<T: Stream> Samples<T> {
    pub async fn count(&self) -> Result<u64> {
        let client = &self.execution.client;
        client.ensure_open()?;
        let name = resolve(&self.execution.detail().await?, &self.selector)?;
        let options = EvidenceSamplesCountOptions { context: client.context.clone() };
        Ok(client.resources.evidence.samples.count_with(self.execution.identifier(), name, "", options).await?)
    }

    /// The newest captured sample's row.
    pub async fn last(&self) -> Result<T> {
        let decoder = Decoder::<T>::new(&self.execution, &self.selector).await?;
        let page = PageRequest { page_size: 1, ..Default::default() };
        let newest = self.page(&decoder.name, None, page, true).await?.samples.pop();
        Ok(decoder.sample(newest.ok_or_else(|| Error::Invalid("Read Sample: Capture a Value Before Reading It".into()))?)?.value)
    }

    /// Every selected row, read into memory; `follow()` hands them over one at a time.
    pub async fn read(&self) -> Result<Vec<SampleRow<T>>> {
        let mut paging = Paging::default();
        let mut rows = Vec::new();
        let decoder = Decoder::<T>::new(&self.execution, &self.selector).await?;
        loop {
            let page = PageRequest {
                page_token: paging.token.clone(),
                ..Default::default()
            };
            let page = self.page(&decoder.name, paging.at.clone(), page, false).await?;
            for row in page.samples {
                rows.push(decoder.sample(row)?);
            }
            if !paging.advance(page.resolved_at, page.next_page_token)? {
                break;
            }
        }
        Ok(rows)
    }

    pub fn follow(&self) -> Follow<SampleRow<T>> {
        self.follow_with(Arc::default())
    }

    // With latest, Every Pass Reads Only the Newest Sample Beyond the Previous One.
    pub(super) fn follow_with(&self, latest: Arc<AtomicBool>) -> Follow<SampleRow<T>> {
        let samples = Samples {
            execution: self.execution.clone(),
            selector: self.selector.clone(),
            marker: PhantomData,
        };
        Follow::new(&self.execution, "evidence.samples.watch", SampleSource { samples, latest, decoder: None })
    }

    async fn page(&self, name: &str, at: Option<ReadCut>, page: PageRequest, latest: bool) -> Result<SamplesListResponse> {
        let client = &self.execution.client;
        client.ensure_open()?;
        let options = EvidenceSamplesListOptions {
            latest: Some(latest),
            at,
            page: Some(page),
            context: client.context.clone(),
            ..Default::default()
        };
        Ok(client.resources.evidence.samples.list_with(self.scope(), vec![name.to_owned()], options).await?)
    }

    fn scope(&self) -> EvidenceScope {
        EvidenceScope {
            execution_id: Some(self.execution.identifier().into()),
            ..Default::default()
        }
    }
}

impl<R: Send + 'static> Follow<R> {
    fn new(execution: &Execution, action: &'static str, source: impl Source<R> + 'static) -> Self {
        Self {
            execution: execution.clone(),
            source: Box::new(source),
            watch: None,
            rows: VecDeque::new(),
            after: None,
            final_pass: false,
            ended: false,
            reconnect: Reconnect::new(action, execution.client.reconnect_timeout),
        }
    }

    pub async fn next(&mut self) -> Result<Option<R>> {
        loop {
            if let Some(row) = self.rows.pop_front() {
                return Ok(Some(row));
            }
            if self.ended {
                return Ok(None);
            }
            let Some(watch) = self.watch.as_mut() else {
                self.open().await?;
                continue;
            };
            let frame = watch.next().await;
            match frame {
                Ok(Some(batch)) => {
                    self.reconnect.received();
                    let Some(batch) = batch else {
                        self.watch = None;
                        continue;
                    };
                    for (sequence, row) in batch {
                        self.after = Some(sequence);
                        self.rows.push_back(row);
                    }
                }
                // Every Pass Replays Its Selection; a Clean End Is Final Only for a Pass Opened After the Execution Closed.
                Ok(None) => {
                    self.watch = None;
                    self.ended = self.final_pass;
                }
                Err(status) => {
                    self.watch = None;
                    self.reconnect.reopen(status).await?;
                }
            }
        }
    }

    async fn open(&mut self) -> Result<()> {
        self.execution.client.ensure_open()?;
        let detail = match self.execution.detail().await {
            Ok(detail) => detail,
            Err(Error::Transport(status)) => return self.reconnect.reopen(status).await,
            Err(error) => return Err(error),
        };
        self.final_pass = detail.summary.is_none_or(|summary| summary.state() != ExecutionState::Open);
        match self.source.open(self.after).await {
            Ok(watch) => self.watch = Some(watch),
            Err(Error::Transport(status)) => self.reconnect.reopen(status).await?,
            Err(error) => return Err(error),
        }
        Ok(())
    }
}

impl<T: Record> Source<RecordRow<T>> for RecordSource<T> {
    fn open(&mut self, after: Option<u64>) -> Opening<'_, RecordRow<T>> {
        Box::pin(async move {
            let decoder = match &self.decoder {
                Some(decoder) => decoder.clone(),
                None => self.decoder.insert(Arc::new(Decoder::new(&self.records.execution, &self.records.selector).await?)).clone(),
            };
            let client = &self.records.execution.client;
            let watch = client
                .resources
                .evidence
                .records
                .watch_with(
                    &decoder.name,
                    EvidenceRecordsWatchOptions {
                        selection: Some(self.records.selection().await?),
                        context: client.context.clone(),
                        ..Default::default()
                    },
                )
                .await?;
            let mut after = after;
            Ok(watch.map(move |frame| {
                if frame.resync_required.is_some() {
                    return Ok(None);
                }
                batch(&mut after, frame.records.into_iter().map(|record| Ok((record.sequence, record))), |record| decoder.record(record))
            }))
        })
    }
}

impl<T: Stream> Source<SampleRow<T>> for SampleSource<T> {
    fn open(&mut self, after: Option<u64>) -> Opening<'_, SampleRow<T>> {
        Box::pin(async move {
            let decoder = match &self.decoder {
                Some(decoder) => decoder.clone(),
                None => self.decoder.insert(Arc::new(Decoder::new(&self.samples.execution, &self.samples.selector).await?)).clone(),
            };
            let latest = self.latest.load(Ordering::Acquire);
            let client = &self.samples.execution.client;
            let watch = client
                .resources
                .evidence
                .samples
                .watch_with(
                    self.samples.scope(),
                    vec![decoder.name.clone()],
                    EvidenceSamplesWatchOptions {
                        latest: Some(latest),
                        page: latest.then(|| PageRequest { page_size: 1, ..Default::default() }),
                        context: client.context.clone(),
                        ..Default::default()
                    },
                )
                .await?;
            let mut after = after;
            Ok(watch.map(move |frame| {
                if frame.resync_required.is_some() {
                    return Ok(None);
                }
                let samples = frame.samples.into_iter().map(|sample| Ok((sample.sequence, sample)));
                batch(&mut after, samples, |sample| decoder.sample(sample))
            }))
        })
    }
}

impl<T: Row> Decoder<T> {
    async fn new(execution: &Execution, selector: &str) -> Result<Self> {
        let detail = execution.detail().await?;
        let name = resolve(&detail, selector)?;
        let mut schemas = FrozenSchemaCache::default();
        let types = schemas.get(&execution.client, &detail).await?;
        let bindings = detail.schemas.as_ref().ok_or_else(|| Error::Invalid("Decode Evidence: Return Frozen Schema Bindings".into()))?;
        let message = bindings
            .records
            .iter()
            .find(|record| record.record_type == name)
            .map(|record| record.message_name.as_str())
            .or_else(|| bindings.streams.iter().find(|stream| stream.stream == name).map(|stream| stream.message_name.as_str()))
            .ok_or_else(|| Error::Invalid("Decode Evidence: Select a Frozen Record or Stream Identity".into()))?;
        let expected = T::name();
        if message != expected {
            return Err(Error::Invalid(format!("Decode Evidence: Select the Frozen Row Type {message}, Rather Than {expected}")));
        }
        validate_schema::<T>(&types, message)?;
        let pool = DescriptorPool::from_file_descriptor_set(types.as_ref().clone())
            .map_err(|error| Error::Invalid(format!("Read Frozen Schemas: {error}")))?;
        let descriptor = pool
            .get_message_by_name(message)
            .ok_or_else(|| Error::Invalid("Decode Evidence: Restore the Frozen Message Descriptor".into()))?;
        Ok(Self { name, descriptor, marker: PhantomData })
    }

    fn decode(&self, bytes: &[u8]) -> Result<T> {
        let frozen = DynamicMessage::decode(self.descriptor.clone(), bytes)
            .map_err(|error| Error::Invalid(format!("Decode Frozen Evidence: {error}")))?;
        payload::decode(&frozen.encode_to_vec())
    }

    fn record(&self, record: CapturedRecord) -> Result<RecordRow<T>> {
        Ok(RecordRow {
            value: self.decode(&record.payload)?,
            identifier: record.record_id,
            ordinal: record.sequence,
            timestamp: record.timestamp,
        })
    }

    fn sample(&self, sample: TelemetrySample) -> Result<SampleRow<T>> {
        Ok(SampleRow {
            value: self.decode(&sample.payload)?,
            identifier: sample.sample_id,
            ordinal: sample.sequence,
            timestamp: sample.timestamp,
            received_at: sample.received_at,
            stream: sample.stream,
            source: sample.source,
        })
    }
}

/* === Public Functions === */

/* === Private Functions === */

// A Declaration Names Its Local Identifier; It Selects the One Frozen Name Ending With It.
fn resolve(detail: &ExecutionDetail, selector: &str) -> Result<String> {
    let bindings = detail.schemas.as_ref().ok_or_else(|| Error::Invalid("Decode Evidence: Return Frozen Schema Bindings".into()))?;
    let names = bindings.records.iter().map(|record| &record.record_type).chain(bindings.streams.iter().map(|stream| &stream.stream));
    let suffix = format!(".{selector}");
    let matches = names.filter(|name| *name == selector || name.ends_with(&suffix)).collect::<Vec<_>>();
    match matches.as_slice() {
        [name] => Ok((*name).clone()),
        [] => Err(Error::Invalid("Decode Evidence: Select a Frozen Record or Stream Identity".into())),
        _ if matches.iter().any(|name| *name == selector) => Ok(selector.into()),
        _ => Err(Error::Invalid(format!("Select Evidence: Name {selector} in Full; Several Frozen Identities End With It"))),
    }
}

// Decode Only the Rows Beyond the Last One Followed; a Reopened Pass Replays the Rest.
fn batch<V, R>(
    after: &mut Option<u64>, values: impl IntoIterator<Item = Result<(u64, V)>>, decode: impl Fn(V) -> Result<R>,
) -> std::result::Result<Batch<R>, Status> {
    let mut rows = Vec::new();
    for value in values {
        let (sequence, value) = value.map_err(|error| Status::data_loss(error.to_string()))?;
        if after.is_some_and(|after| sequence <= after) {
            continue;
        }
        *after = Some(sequence);
        rows.push((sequence, decode(value).map_err(|error| Status::data_loss(error.to_string()))?));
    }
    Ok(Some(rows))
}

fn validate_schema<T: Row>(types: &FileDescriptorSet, name: &str) -> Result<()> {
    let frozen = schema::message_types(types, name).map_err(|error| Error::Invalid(format!("Read Frozen Schema: {error}")))?;
    let declared =
        schema::message_types(&T::types(), name).map_err(|error| Error::Invalid(format!("Read Requested Row Schema: {error}")))?;
    if frozen != declared {
        return Err(Error::Invalid("Decode Evidence: Choose a Row Type Matching the Frozen Schema".into()));
    }
    Ok(())
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use prost_types::field_descriptor_proto::Type;

    use super::{Paging, resolve, validate_schema};
    use crate::client::{ExecutionDetail, FrozenSchemas, RecordSchema, TelemetrySchema};
    use crate::{Position, ReadCut};
    use ::harmos::sdk::Message;

    #[derive(dokime::Record)]
    struct Flag {
        #[dokime(label = "Raised")]
        raised: bool,
    }

    #[test]
    fn pages_retain_the_first_cut_and_refuse_repeated_tokens() {
        let cut = ReadCut {
            positions: vec![Position { sequence: 9, ..Default::default() }],
            ..Default::default()
        };
        let mut paging = Paging::default();
        assert!(paging.advance(Some(cut.clone()), "second".into()).unwrap());
        assert!(paging.advance(Some(cut.clone()), "second".into()).is_err());
        assert!(paging.advance(Some(ReadCut::default()), "third".into()).is_err());
        assert!(paging.advance(None, String::new()).is_err());
        assert!(!paging.advance(Some(cut), String::new()).unwrap());
    }

    #[test]
    fn declarations_select_the_one_frozen_name_ending_with_their_identifier() {
        let record = |record_type: &str| RecordSchema {
            record_type: record_type.into(),
            ..Default::default()
        };
        let detail = ExecutionDetail {
            schemas: Some(FrozenSchemas {
                records: vec![record("suite.capture.value"), record("suite.capture.step.value"), record("suite.capture.flag")],
                streams: vec![TelemetrySchema {
                    stream: "plugin.readings".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(resolve(&detail, "suite.capture.value").unwrap(), "suite.capture.value");
        assert_eq!(resolve(&detail, "flag").unwrap(), "suite.capture.flag");
        assert_eq!(resolve(&detail, "readings").unwrap(), "plugin.readings");
        assert!(resolve(&detail, "value").is_err() && resolve(&detail, "missing").is_err() && resolve(&detail, "").is_err());
    }

    #[test]
    fn matching_names_do_not_hide_changed_frozen_field_types() {
        let (mut types, name) = (Flag::types(), Flag::name());
        assert!(validate_schema::<Flag>(&types, &name).is_ok());
        let messages = types.file.iter_mut().flat_map(|file| &mut file.message_type);
        let message = messages.into_iter().find(|message| message.name.as_deref() == Some("Flag")).unwrap();
        message.field[0].r#type = Some(Type::Int64 as i32);
        assert!(validate_schema::<Flag>(&types, &name).is_err());
    }
}
