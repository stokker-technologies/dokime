/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Capture Native Report Responses

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};
use std::io::{Read, Write};
use std::time::Instant;

// Third Party Imports
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use harmos_operations::storage::{GetFileBytes, GetFileBytesRequest};
use harmos_protocol::model::{Declarations, FileReference, History, PageRequest, Position, ReadCut};
use harmos_runtime::storage;
use prost::Message;

// Local Imports
use crate::host::files::transfer;
use crate::host::plots::snapshots::list;
use crate::host::{Context, documents};
use crate::{Error, Result};
use dokime_protocol::host::{self, evidence, executions, plots};
use dokime_protocol::model::{ArtifactScope, Downsample, EvidenceScope, PlotKind, Suites};
use dokime_protocol::zoom;
use dokime_storage::{ExecutionCut, ExecutionState, Store};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub(super) async fn collect(context: &Context, subject: &host::report_subject::Kind) -> Result<(host::ReportCapture, ReadCut)> {
    let phase = Instant::now();
    let store = context.host.store();
    let (reader, _cancellation) = store.read_session()?;
    let (cycle, execution) = match subject {
        host::report_subject::Kind::Execution(id) => (reader.metadata(id)?.execution.cycle, Some(id.clone())),
        host::report_subject::Kind::Cycle(id) => (id.clone(), None),
    };
    let mut cuts = Vec::new();
    for id in reader.cycle_executions(&cycle)? {
        if execution.as_ref().is_some_and(|selected| selected != &id) {
            continue;
        }
        let cut = reader.cut(&id)?;
        if cut.state != ExecutionState::Sealed {
            return Err(Error::Precondition("Create Report: Wait Until the Execution Is Sealed".into()));
        }
        cuts.push(cut);
    }
    if cuts.is_empty() && execution.is_some() {
        return Err(Error::Invalid("Create Report: Select an Existing Execution or Cycle with Sealed Executions".into()));
    }
    let resolved_at = ReadCut {
        positions: cuts
            .iter()
            .map(|cut| Position {
                history: Some(History {
                    store: context.host.identity().backend_id,
                    epoch: cut.execution.identifier.clone(),
                }),
                sequence: cut.frontier,
            })
            .collect(),
        revisions: Vec::new(),
    };
    tracing::debug!(phase = "resolve_cut", elapsed_ms = phase.elapsed().as_secs_f64() * 1000.0, "Report Stage");
    let phase = Instant::now();
    let mut capture = host::ReportCapture {
        report: Some(host::ReportMetadata {
            test_cycle_id: cycle.clone(),
            test_execution_id: execution.clone(),
            identifier: if execution.is_some() { "execution".into() } else { "cycle".into() },
            generated_at: Some(crate::host::projection::timestamp(context.host.now_ns())),
            origin: host::ReportOrigin::Current as i32,
            ..Default::default()
        }),
        cycle: Some(
            crate::host::cycles::get::handle(
                context,
                host::CyclesGetRequest {
                    name: cycle.clone(),
                    ..Default::default()
                },
            )
            .await
            .map(|mut state| {
                // A Report Keeps What the Cycle Is, Not the Host's Change Counter at Render Time.
                if let Some(summary) = state.cycle.as_mut() {
                    summary.observed_cursor = None;
                }
                state
            })?,
        ),
        appearance: Some(crate::host::backend::appearance::handle(context, host::BackendAppearanceRequest::default()).await?),
        ..Default::default()
    };
    // An Execution Report Is Frozen at Its Seal; a Cycle Report Is Sealed Once Its Cycle Is.
    if (execution.is_some() || capture.cycle.as_ref().and_then(|cycle| cycle.cycle.as_ref()).is_some_and(|cycle| cycle.sealed))
        && let Some(report) = capture.report.as_mut()
    {
        report.origin = host::ReportOrigin::Sealed as i32;
    }
    let cases = crate::host::cases::list::handle(
        context,
        host::CasesListRequest {
            parent: cycle.clone(),
            ..Default::default()
        },
    )
    .await?;
    for case in cases.cases {
        capture.cases.push(host::ReportCase {
            detail: Some(
                crate::host::cases::get::handle(
                    context,
                    host::CasesGetRequest {
                        parent: cycle.clone(),
                        name: case.case_id.clone(),
                        ..Default::default()
                    },
                )
                .await?,
            ),
            parameters: Some(
                crate::host::cases::parameters::handle(
                    context,
                    host::CasesParametersRequest {
                        parent: cycle.clone(),
                        name: case.case_id,
                        ..Default::default()
                    },
                )
                .await?,
            ),
        });
    }
    tracing::debug!(phase = "planning", elapsed_ms = phase.elapsed().as_secs_f64() * 1000.0, "Report Stage");
    let bounds = list::Bounds {
        maximum: context.settings.page_items,
        now_ns: context.host.now_ns(),
        epoch: &context.host.identity().epoch,
        message_bytes: None,
    };
    let mut suites = BTreeSet::new();
    for cut in &cuts {
        let id = &cut.execution.identifier;
        let declarations = Declarations::decode(cut.execution.catalog.as_slice())?;
        for section in declarations.sections {
            if section.r#type != "dokime.model.v1.Suites" {
                continue;
            }
            for suite in Suites::decode(section.payload.as_slice())?.suites {
                let key = suite.metadata.as_ref().map(|metadata| metadata.identifier.clone()).unwrap_or_default();
                if suites.insert(key) {
                    capture.suites.push(host::SuitesGetResponse { value: Some(suite), ..Default::default() });
                }
            }
        }
        if execution.is_none() {
            // A Cycle Report Reuses Each Execution's Frozen Capture Instead of Rendering It Again.
            let frozen = frozen_capture(context, id).await?;
            capture.files.extend(frozen.files);
            capture.executions.extend(frozen.executions);
            continue;
        }
        let scope = host::DocumentScope {
            cycle_id: cycle.clone(),
            execution_id: id.clone(),
            ..Default::default()
        };
        // The Document and Its Plots, the Execution Detail, Its Schemas and Its Traceability Read Concurrently.
        let documented = async {
            let phase = Instant::now();
            let mut document = documents::get::response_at(context, scope, std::slice::from_ref(cut), &reader).await?;
            tracing::debug!(phase = "documents", elapsed_ms = phase.elapsed().as_secs_f64() * 1000.0, "Report Stage");
            let phase = Instant::now();
            let envelopes = capture_plots(Some(context), &reader, &mut document, Some(cut), bounds).await?;
            tracing::debug!(phase = "plots", elapsed_ms = phase.elapsed().as_secs_f64() * 1000.0, plots = envelopes.len(), "Report Stage");
            Ok::<_, Error>((document, envelopes))
        };
        let detail = crate::host::executions::get::handle(context, host::ExecutionsGetRequest { name: id.clone(), ..Default::default() });
        let schemas = async {
            let phase = Instant::now();
            let mut pages = Vec::new();
            let mut at = None;
            let mut token = String::new();
            loop {
                let reply = crate::host::executions::schemas::get::handle(
                    context,
                    executions::SchemasGetRequest {
                        name: id.clone(),
                        at: at.clone(),
                        page: Some(PageRequest { page_token: token, ..Default::default() }),
                    },
                )
                .await?;
                at = reply.resolved_at.clone();
                token = reply.next_page_token.clone();
                pages.push(reply);
                if token.is_empty() {
                    break;
                }
            }
            tracing::debug!(phase = "schemas", elapsed_ms = phase.elapsed().as_secs_f64() * 1000.0, "Report Stage");
            Ok::<_, Error>(pages)
        };
        let traceability = async {
            let phase = Instant::now();
            let mut pages = Vec::new();
            let mut at = None;
            let mut token = String::new();
            loop {
                let reply = crate::host::evidence::traceability::get::handle(
                    context,
                    evidence::TraceabilityGetRequest {
                        scope: Some(EvidenceScope {
                            cycle_id: Some(cycle.clone()),
                            execution_id: Some(id.clone()),
                            ..Default::default()
                        }),
                        at: at.clone(),
                        page: Some(PageRequest { page_token: token, ..Default::default() }),
                        ..Default::default()
                    },
                )
                .await?;
                at = reply.resolved_at.clone();
                token = reply.next_page_token.clone();
                pages.push(reply);
                if token.is_empty() {
                    break;
                }
            }
            tracing::debug!(phase = "traceability", elapsed_ms = phase.elapsed().as_secs_f64() * 1000.0, "Report Stage");
            Ok::<_, Error>(pages)
        };
        // The Execution's Prompts and Answers, So Answer Rows and Plot Markers Read One History.
        let prompts = async {
            let phase = Instant::now();
            let mut pages = Vec::new();
            let mut at = None;
            let mut token = String::new();
            loop {
                let reply = crate::host::prompts::list::handle(
                    context,
                    host::PromptsListRequest {
                        execution_id: Some(id.clone()),
                        at: at.clone(),
                        page: Some(PageRequest { page_token: token, ..Default::default() }),
                        ..Default::default()
                    },
                )
                .await?;
                at = reply.resolved_at.clone();
                token = reply.next_page_token.clone();
                pages.push(reply);
                if token.is_empty() {
                    break;
                }
            }
            tracing::debug!(phase = "prompts", elapsed_ms = phase.elapsed().as_secs_f64() * 1000.0, "Report Stage");
            Ok::<_, Error>(pages)
        };
        let ((document, envelopes), detail, schemas, traceability, prompts) =
            tokio::try_join!(documented, detail, schemas, traceability, prompts)?;
        let captured = host::ReportExecution {
            detail: Some(detail),
            inputs: Some(crate::host::executions::parameters::response_at(&reader, cut, host::ExecutionParameterSet::Inputs as i32)?),
            outputs: Some(crate::host::executions::parameters::response_at(&reader, cut, host::ExecutionParameterSet::Outputs as i32)?),
            steps: Some(crate::host::executions::steps::response_at(&reader, cut)?),
            document: Some(document),
            plots: Some(plots::SnapshotsListResponse {
                envelopes,
                resolved_at: Some(ReadCut {
                    positions: vec![resolved_at.positions[capture.executions.len()].clone()],
                    revisions: Vec::new(),
                }),
                ..Default::default()
            }),
            schemas,
            traceability,
            prompts,
        };
        capture.executions.push(captured);
    }
    if execution.is_none() {
        let scope = host::DocumentScope {
            cycle_id: cycle.clone(),
            ..Default::default()
        };
        let mut document = documents::get::response_at(context, scope, &cuts, &reader).await?;
        let envelopes = capture_plots(Some(context), &reader, &mut document, None, bounds).await?;
        capture.plots = Some(plots::SnapshotsListResponse {
            envelopes,
            resolved_at: Some(resolved_at.clone()),
            ..Default::default()
        });
        capture.document = Some(document);
    }
    let selection = Some(evidence::AnnotationSelection {
        owner: Some(evidence::AnnotationOwner {
            owner: Some(evidence::AnnotationOwnerOwner {
                kind: Some(match &execution {
                    Some(id) => evidence::annotation_owner_owner::Kind::Execution(evidence::ExecutionNoteOwner {
                        cycle_id: cycle.clone(),
                        execution_id: id.clone(),
                    }),
                    None => evidence::annotation_owner_owner::Kind::CycleId(cycle.clone()),
                }),
            }),
        }),
        include_context: false,
    });
    let scope = EvidenceScope {
        cycle_id: Some(cycle),
        execution_id: execution,
        ..Default::default()
    };
    // Notes, Records and Artifacts Read Concurrently, and Each Artifact's File Concurrently With the Others.
    let notes = async {
        let phase = Instant::now();
        let notes = crate::host::evidence::notes::list::capture(context, selection).await?;
        tracing::debug!(phase = "notes", elapsed_ms = phase.elapsed().as_secs_f64() * 1000.0, "Report Stage");
        Ok::<_, Error>(notes)
    };
    let records = async {
        let phase = Instant::now();
        let mut pages = Vec::new();
        let mut at = None;
        let mut token = String::new();
        loop {
            let reply = crate::host::evidence::records::list::handle(
                context,
                evidence::RecordsListRequest {
                    selection: Some(evidence::CapturedRecordSelection {
                        scope: Some(scope.clone()),
                        ..Default::default()
                    }),
                    at: at.clone(),
                    page: Some(PageRequest { page_token: token, ..Default::default() }),
                    ..Default::default()
                },
            )
            .await?;
            at = reply.resolved_at.clone();
            token = reply.next_page_token.clone();
            pages.push(reply);
            if token.is_empty() {
                break;
            }
        }
        tracing::debug!(
            phase = "records",
            elapsed_ms = phase.elapsed().as_secs_f64() * 1000.0,
            records = pages.iter().map(|page| page.records.len()).sum::<usize>(),
            "Report Stage"
        );
        Ok::<_, Error>(pages)
    };
    let artifacts = async {
        let phase = Instant::now();
        // Captured Through Current Reads: Retaining a View per Artifact Churned the Bounded View Set and Retired the List's.
        let selected = ArtifactScope {
            cycle_id: scope.cycle_id.clone(),
            execution_id: scope.execution_id.clone(),
            ..Default::default()
        };
        let mut reads = tokio::task::JoinSet::new();
        for (index, artifact) in crate::host::content::artifacts::list::current(context, Some(&selected)).await?.into_iter().enumerate() {
            let context = context.clone();
            reads.spawn(async move {
                let reply = crate::host::content::artifacts::get::current(&context, &artifact.artifact_id).await?;
                let file = match &reply.file {
                    Some(file) => Some(read_file(&context, file).await?),
                    None => None,
                };
                Ok::<_, Error>((index, reply, file))
            });
        }
        let mut read = Vec::new();
        while let Some(joined) = reads.join_next().await {
            read.push(joined.map_err(|source| Error::Invalid(format!("Create Report: Read Its Artifacts: {source}")))??);
        }
        // Artifacts Keep Their Listed Order, Whichever Read Finished First.
        read.sort_by_key(|(index, _, _)| *index);
        tracing::debug!(phase = "artifacts", elapsed_ms = phase.elapsed().as_secs_f64() * 1000.0, "Report Stage");
        Ok::<_, Error>(read)
    };
    let (notes, records, artifacts) = tokio::try_join!(notes, records, artifacts)?;
    capture.notes = notes;
    capture.records = records;
    for (_, reply, file) in artifacts {
        capture.files.extend(file);
        capture.artifacts.push(reply);
    }
    let mut embedded = BTreeSet::new();
    capture.files.retain(|file| embedded.insert(file.file.as_ref().map(|file| (file.length, file.sha256.clone()))));
    Ok((capture, resolved_at))
}

// The document describes the author's view. Only the frozen read needs zoom detail.
fn detail_request(plot: &plots::PlotRequest, frontier: u64) -> plots::PlotRequest {
    let mut request = plot.clone();
    if zoom::sampled(plot) {
        let fields = plot.y_expressions.len().max(plot.y_keys.len()).max(1) as u64;
        let limit = (zoom::POINTS * 3 / 4 / fields).max(4);
        // The frontier bounds every stream's row count. Keep the original
        // selection when it already returns all samples within the budget.
        if frontier > plot.max_points.unwrap_or(crate::host::plots::snapshots::list::DEFAULT_POINTS).min(limit)
            || plot.plot_type() == PlotKind::FrequencySeries
        {
            request.max_points = Some(limit);
            request.panel_width = None;
            request.technique = Downsample::MinMax as i32;
        }
    }
    request
}

// Keep Each Card's Presentation, but Point Identical Requests at One Frozen Snapshot.
fn unique_plot(plot: &mut plots::PlotRequest, ids: &mut BTreeMap<Vec<u8>, String>) -> bool {
    let Some(id) = plot.plot_id.take() else { return true };
    match ids.entry(plot.encode_to_vec()) {
        Entry::Occupied(entry) => {
            plot.plot_id = Some(entry.get().clone());
            false
        }
        Entry::Vacant(entry) => {
            plot.plot_id = Some(id.clone());
            entry.insert(id);
            true
        }
    }
}

pub(super) fn encode(capture: &host::ReportCapture) -> Result<String> {
    let bytes = capture.encode_to_vec();
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    let compressed = encoder
        .write_all(&bytes)
        .and_then(|_| encoder.finish())
        .map_err(|_| Error::Invalid("Create Report: Cannot Compress the Capture".into()))?;
    Ok(STANDARD.encode(if compressed.len() < bytes.len() { compressed } else { bytes }))
}

/// The Capture a Frozen Report Embeds, Read Back From Its HTML.
pub fn embedded(html: &[u8]) -> Result<host::ReportCapture> {
    let missing = || Error::Precondition("Create Report: Restore the Frozen Report's Embedded Data".into());
    let element = b"id=\"hub-report-data\"";
    let start = html.windows(element.len()).position(|window| window == element).ok_or_else(missing)?;
    let start = start + html[start..].iter().position(|byte| *byte == b'>').ok_or_else(missing)? + 1;
    let end = start + html[start..].iter().position(|byte| *byte == b'<').ok_or_else(missing)?;
    let data = STANDARD.decode(&html[start..end]).map_err(|_| missing())?;
    let mut expanded = Vec::new();
    let bytes = if data.starts_with(&[0x1f, 0x8b]) {
        GzDecoder::new(data.as_slice()).read_to_end(&mut expanded).map_err(|_| missing())?;
        &expanded
    } else {
        &data
    };
    Ok(host::ReportCapture::decode(bytes.as_slice())?)
}

/* === Private Functions === */

/// Reads the Document's Plots at Its Cut. A Card Whose Declaration Cannot Be Plotted Shows Its Failure, as It Does Live,
/// While Evidence the Host Cannot Read Fails the Capture.
async fn capture_plots(
    context: Option<&Context>, store: &Store, document: &mut host::DocumentsGetResponse, cut: Option<&ExecutionCut>,
    bounds: list::Bounds<'_>,
) -> Result<Vec<plots::PlotEnvelope>> {
    let (mut requests, mut envelopes) = (Vec::new(), Vec::new());
    // Halving a Refused Batch Finds the Refused Card and Keeps the Other Plots Reading Together, in Document Order.
    let mut pending = vec![plot_requests(document)?];
    while let Some(mut batch) = pending.pop() {
        let reads = batch.iter().map(|plot| cut.map_or_else(|| plot.clone(), |cut| detail_request(plot, cut.frontier))).collect();
        match list::batch(context, store, reads, cut, bounds).await {
            Ok(read) => {
                envelopes.extend(read);
                requests.extend(batch);
            }
            Err(error) if !refused(&error) => return Err(error),
            Err(error) if batch.len() == 1 => fail_plot(document, &batch[0], &error),
            Err(_) => {
                let rest = batch.split_off(batch.len() / 2);
                pending.extend([rest, batch]);
            }
        }
    }
    if cut.is_some() {
        zoom::index(&requests, &mut envelopes);
    }
    Ok(envelopes)
}

/// Whether a Plot Was Refused for What Its Card Declares, Including Too Few Display Points for the Runs It Overlays.
/// A Capture Sets No Reply Byte Bound, So That Is the Only Bound a Card Can Exceed.
fn refused(error: &Error) -> bool {
    matches!(error, Error::Invalid(_) | Error::Bound(_) | Error::Storage(dokime_storage::Error::Declaration(_)))
}

/// Every Card Sharing the Refused Request Shows the Failure in Place of Its Plot.
fn fail_plot(document: &mut host::DocumentsGetResponse, request: &plots::PlotRequest, error: &Error) {
    for frame in &mut document.frames {
        if let Some(host::document_frame_frame::Kind::Binding(binding)) = frame.frame.as_mut().and_then(|frame| frame.kind.as_mut())
            && let Some(result) = binding.result.as_mut()
            && matches!(&result.kind, Some(host::document_binding_result::Kind::Plot(plot)) if plot.request.as_ref() == Some(request))
        {
            result.kind = Some(host::document_binding_result::Kind::Failure(host::DocumentCardFailure {
                code: "plot_query_failed".into(),
                message: error.to_string(),
                budget: None,
            }));
        }
    }
}

fn plot_requests(document: &mut host::DocumentsGetResponse) -> Result<Vec<plots::PlotRequest>> {
    let mut requests = Vec::new();
    let mut ids = BTreeMap::new();
    for frame in &mut document.frames {
        let Some(host::document_frame_frame::Kind::Binding(binding)) = frame.frame.as_mut().and_then(|frame| frame.kind.as_mut()) else {
            continue;
        };
        let Some(host::document_binding_result::Kind::Plot(plot)) = binding.result.as_mut().and_then(|result| result.kind.as_mut()) else {
            continue;
        };
        let plot = plot.request.as_mut().ok_or_else(|| Error::Invalid("Create Report: Restore the Bound Plot Request".into()))?;
        if unique_plot(plot, &mut ids) {
            requests.push(plot.clone());
        }
    }
    Ok(requests)
}

/// The Execution's Frozen Report Capture; Cycle Reports Freeze Their Executions Before Rendering.
async fn frozen_capture(context: &Context, execution: &str) -> Result<host::ReportCapture> {
    let file = super::create::frozen(context, execution)
        .await?
        .and_then(|report| report.file)
        .ok_or_else(|| Error::Precondition("Create Report: Freeze the Execution's Report First".into()))?;
    embedded(&html(context, &file).await?)
}

/// A Retained Report's HTML, Read in Chunks.
async fn html(context: &Context, file: &FileReference) -> Result<Vec<u8>> {
    let length = file.length;
    let file = storage::FileReference::try_from(file.clone()).map_err(|cause| Error::Invalid(format!("Read Report: {cause}")))?;
    let max_bytes = transfer::chunk_bytes(context).await? as u64;
    let mut html = Vec::new();
    while (html.len() as u64) < length {
        let request = GetFileBytesRequest {
            file: Some(file.clone()),
            offset: html.len() as u64,
            max_bytes,
            at: None,
        };
        let response = context.storage::<GetFileBytes>(request).await?;
        if response.data.is_empty() {
            return Err(Error::Precondition("Read Report: Restore Its Complete File".into()));
        }
        html.extend(response.data);
    }
    Ok(html)
}

async fn read_file(context: &Context, file: &FileReference) -> Result<host::ReportFile> {
    let mut captured = host::ReportFile {
        file: Some(file.clone()),
        reads: Vec::new(),
    };
    let mut offset = 0;
    let mut at = None;
    while offset < file.length {
        let reply = crate::host::files::read::handle(
            context,
            host::FilesReadRequest {
                file: Some(file.clone()),
                offset,
                max_bytes: 0,
                at: at.clone(),
            },
        )
        .await?;
        if reply.data.is_empty() || reply.total_length != file.length || reply.sha256 != file.sha256 {
            return Err(Error::Invalid("Create Report: Restore the Immutable File Length and Digest".into()));
        }
        offset += reply.data.len() as u64;
        at = reply.resolved_at.clone();
        captured.reads.push(reply);
    }
    Ok(captured)
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;
    use dokime_protocol::model::{
        ArithmeticExpression, ArithmeticOperator, DataExpression, FieldReference, Origin, PluginRun, data_expression, origin,
    };
    use dokime_storage::{Execution, Sample};
    use harmos_protocol::model::StreamDeclaration;
    use prost_types::{DescriptorProto, FieldDescriptorProto, FileDescriptorProto, FileDescriptorSet, field_descriptor_proto::Type};

    #[test]
    fn the_frozen_read_shares_one_budget_without_changing_the_authored_plot() {
        for kind in [PlotKind::TimeSeries, PlotKind::Xy, PlotKind::Trajectory, PlotKind::FrequencySeries] {
            let plot = plots::PlotRequest {
                plot_type: kind as i32,
                max_points: Some(64),
                panel_width: Some(16),
                y_keys: vec!["a".into(), "b".into()],
                ..Default::default()
            };
            let read = detail_request(&plot, 2 * zoom::POINTS);
            assert_eq!(read.max_points, Some(zoom::POINTS * 3 / 8));
            assert_eq!(read.panel_width, None);
            assert_eq!(read.technique(), Downsample::MinMax);
            assert_eq!(plot.max_points, Some(64));
        }
        let histogram = plots::PlotRequest {
            plot_type: PlotKind::Histogram as i32,
            ..Default::default()
        };
        assert_eq!(detail_request(&histogram, 2 * zoom::POINTS), histogram);
    }

    #[test]
    fn identical_requests_share_a_snapshot_but_different_windows_do_not() {
        let mut ids = BTreeMap::new();
        let mut plot = plots::PlotRequest {
            plot_id: Some("first".into()),
            ..Default::default()
        };
        assert!(unique_plot(&mut plot, &mut ids));
        plot.plot_id = Some("second".into());
        assert!(!unique_plot(&mut plot, &mut ids));
        assert_eq!(plot.plot_id.as_deref(), Some("first"));
        plot.plot_id = Some("third".into());
        plot.window_s = Some(5.);
        assert!(unique_plot(&mut plot, &mut ids));
    }

    #[test]
    fn frozen_reports_preserve_file_bytes() {
        let capture = host::ReportCapture {
            files: vec![host::ReportFile {
                reads: vec![host::FilesReadResponse {
                    data: vec![42; 8192],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let data = encode(&capture).unwrap();
        assert!(data.len() < capture.encoded_len());
        let html = format!(r#"<script id="hub-report-data">{data}</script>"#);
        assert_eq!(embedded(html.as_bytes()).unwrap(), capture);
    }

    #[derive(Clone, PartialEq, Message)]
    struct Reading {
        #[prost(double, tag = "1")]
        value: f64,
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_card_that_cannot_be_plotted_fails_alone() {
        let root = tempfile::tempdir().unwrap();
        let (store, _attached) = Store::open_attached(root.path()).await.unwrap();
        let row = DescriptorProto {
            name: Some("Reading".into()),
            field: vec![FieldDescriptorProto {
                name: Some("value".into()),
                number: Some(1),
                r#type: Some(Type::Double as i32),
                ..Default::default()
            }],
            ..Default::default()
        };
        let catalog = Declarations {
            types: Some(FileDescriptorSet {
                file: vec![FileDescriptorProto {
                    name: Some("burst.proto".into()),
                    package: Some("burst".into()),
                    syntax: Some("proto3".into()),
                    message_type: vec![row],
                    ..Default::default()
                }],
            }),
            streams: vec![StreamDeclaration {
                id: "burst.temp".into(),
                row: "burst.Reading".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let execution = Execution {
            identifier: "execution".into(),
            cycle: "cycle".into(),
            origin: Some(Origin {
                kind: Some(origin::Kind::PluginRun(PluginRun {
                    test_case: Some(Default::default()),
                    plugin: "plugin".into(),
                    template: "template".into(),
                    digest: vec![1],
                    started_at: Some(Default::default()),
                })),
            }),
            catalog: catalog.encode_to_vec(),
            ..Default::default()
        };
        store.create(&execution).unwrap();
        store.open_stream("execution", "burst.temp").unwrap();
        let samples = [1, 2].map(|sequence| Sample {
            stream: "burst.temp".into(),
            sequence,
            source_ns: sequence as i64 * 1_000_000_000,
            row: Reading { value: sequence as f64 }.encode_to_vec(),
            ..Default::default()
        });
        store.append_samples("execution", &samples).await.unwrap();
        store.flush().await.unwrap();

        let field = |field: &str| DataExpression {
            kind: Some(data_expression::Kind::Stream(FieldReference {
                identifier: "burst.temp".into(),
                field: field.into(),
            })),
            ..Default::default()
        };
        let computed = DataExpression {
            kind: Some(data_expression::Kind::Arithmetic(Box::new(ArithmeticExpression {
                left: Some(Box::new(field("valu"))),
                right: Some(Box::new(field("value"))),
                operator: ArithmeticOperator::Add as i32,
            }))),
            ..Default::default()
        };
        let document = |scope: &EvidenceScope, cards: &[(&str, &DataExpression, Option<u64>)]| host::DocumentsGetResponse {
            frames: cards
                .iter()
                .map(|(id, y, max_points)| host::DocumentFrame {
                    frame: Some(host::DocumentFrameFrame {
                        kind: Some(host::document_frame_frame::Kind::Binding(host::DocumentBinding {
                            source_id: (*id).into(),
                            result: Some(host::DocumentBindingResult {
                                kind: Some(host::document_binding_result::Kind::Plot(host::DocumentPlotDefinition {
                                    request: Some(plots::PlotRequest {
                                        plot_id: Some((*id).into()),
                                        plot_type: PlotKind::TimeSeries as i32,
                                        scope: Some(scope.clone()),
                                        y_expressions: vec![(*y).clone()],
                                        max_points: *max_points,
                                        ..Default::default()
                                    }),
                                    ..Default::default()
                                })),
                            }),
                            ..Default::default()
                        })),
                    }),
                })
                .collect(),
            ..Default::default()
        };
        let failures = |document: &host::DocumentsGetResponse| {
            document
                .frames
                .iter()
                .filter_map(|frame| match frame.frame.as_ref()?.kind.as_ref()? {
                    host::document_frame_frame::Kind::Binding(binding) => match binding.result.as_ref()?.kind.as_ref()? {
                        host::document_binding_result::Kind::Failure(failure) => Some((binding.source_id.clone(), failure.message.clone())),
                        _ => None,
                    },
                    _ => None,
                })
                .collect::<BTreeMap<_, _>>()
        };
        let bounds = list::Bounds {
            maximum: 100,
            now_ns: 0,
            epoch: "epoch",
            message_bytes: None,
        };
        let (value, typo) = (field("value"), field("valu"));
        let labelled = DataExpression { label: "Last".into(), ..value.clone() };
        let cards = [
            ("first", &value, None),
            ("typo", &typo, None),
            ("computed", &computed, None),
            ("same", &typo, None),
            ("last", &labelled, None),
        ];
        let scope = EvidenceScope {
            execution_id: Some("execution".into()),
            ..Default::default()
        };
        let mut captured = document(&scope, &cards);
        let cut = store.cut("execution").unwrap();
        let envelopes = capture_plots(None, &store, &mut captured, Some(&cut), bounds).await.unwrap();
        assert_eq!(envelopes.iter().map(|envelope| envelope.plot_id.as_str()).collect::<Vec<_>>(), ["first", "last"]);
        let failed = failures(&captured);
        assert_eq!(failed.keys().collect::<Vec<_>>(), ["computed", "same", "typo"]);
        assert_eq!(failed["typo"], "Query Plot: Select a Declared Numeric Scalar Field burst.temp.valu");

        // A Cycle Card With Too Few Display Points for Its Runs Leaves the Other Overlays in the Report.
        let cycle = EvidenceScope {
            cycle_id: Some("cycle".into()),
            template_id: Some("template".into()),
            ..Default::default()
        };
        let mut captured = document(&cycle, &[("crowded", &value, Some(3)), ("overlay", &labelled, None)]);
        let envelopes = capture_plots(None, &store, &mut captured, None, bounds).await.unwrap();
        assert_eq!(envelopes.iter().map(|envelope| envelope.plot_id.as_str()).collect::<Vec<_>>(), ["overlay"]);
        assert_eq!(envelopes[0].diagnostics.as_ref().unwrap().raw_point_count, 2);
        let failed = failures(&captured);
        assert_eq!(failed.len(), 1);
        assert_eq!(failed["crowded"], "Query Plot: Allow at Least 4 Points per Run or Select Fewer Runs");

        // A Read the Host Cancels Still Fails the Whole Capture.
        let (reader, cancellation) = store.read_session().unwrap();
        drop(cancellation);
        assert!(matches!(capture_plots(None, &reader, &mut document(&scope, &cards), Some(&cut), bounds).await, Err(Error::Storage(_))));
    }
}
