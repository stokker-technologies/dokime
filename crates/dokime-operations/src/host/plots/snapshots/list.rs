/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Plots Snapshots List

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU128;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::thread;
use std::time::Instant;

// Third Party Imports
use harmos_protocol::model::Declarations;
use harmos_protocol::model::History;
use harmos_runtime::storage::query::scalar::{ExactNumber, ScalarValue};
use prost::Message;
use prost_reflect::DescriptorPool;
use prost_reflect::Kind;
use sha2::{Digest, Sha256};
use tokio::task::JoinSet;
use tracing::dispatcher;

// Local Imports
use super::overlay;
use crate::{
    Error, Result,
    host::{self, Context, evidence::selection, paging, projection, views},
};
use dokime_protocol::host::plots::PlotAnalysis;
use dokime_protocol::host::plots::PlotAnalysisResult;
use dokime_protocol::host::plots::PlotBoxSummaryAnalysis;
use dokime_protocol::host::plots::PlotCartesianMode;
use dokime_protocol::host::plots::PlotColumn;
use dokime_protocol::host::plots::PlotEnvelope;
use dokime_protocol::host::plots::PlotFrame;
use dokime_protocol::host::plots::PlotHistogramAnalysis;
use dokime_protocol::host::plots::PlotMarker;
use dokime_protocol::host::plots::PlotPayload;
use dokime_protocol::host::plots::PlotPayloadDiagnostics;
use dokime_protocol::host::plots::PlotRequest;
use dokime_protocol::host::plots::PlotSeries;
use dokime_protocol::host::plots::PlotStatistics;
use dokime_protocol::host::plots::PlotWindow;
use dokime_protocol::host::plots::SnapshotsListRequest;
use dokime_protocol::host::plots::SnapshotsListResponse;
use dokime_protocol::host::plots::plot_analysis_result;
use dokime_protocol::model::Aggregate;
use dokime_protocol::model::AxisScale;
use dokime_protocol::model::DataExpression;
use dokime_protocol::model::Downsample;
use dokime_protocol::model::FieldReference;
use dokime_protocol::model::FrequencyLevelUnit;
use dokime_protocol::model::PlotIntervalOptions;
use dokime_protocol::model::PlotKind;
use dokime_protocol::model::Reduction;
use dokime_protocol::model::Value;
use dokime_protocol::model::XyInterval;
use dokime_protocol::model::data_expression;
use dokime_protocol::model::origin;
use dokime_protocol::model::value;
use dokime_storage::persisted::Scope;
use dokime_storage::plot_statistics as stats;
use dokime_storage::{ExecutionCut, ExecutionState, FrozenCatalog, KindWindow, NumericWindow, Store};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.plots.Snapshots/List";

// M4 Keeps Four Points per Pixel Column; a 4K-Wide Plot Needs 4 x 3840 to Draw Every Sample Exactly.
pub(crate) const DEFAULT_POINTS: u64 = 15_360;
/// The transform window stays the same across readers regardless of response pagination.
const SPECTRUM_SAMPLES: usize = 1024;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Clone, Copy)]
pub(crate) struct Bounds<'a> {
    pub maximum: usize,
    pub now_ns: i64,
    pub epoch: &'a str,
    pub message_bytes: Option<usize>,
}

struct PlotSource {
    cut: ExecutionCut,
    started_ns: Option<i64>,
    catalog: Arc<FrozenCatalog>,
    pool: DescriptorPool,
}

struct PlotRead<'a> {
    store: &'a Store,
    cut: &'a ExecutionCut,
    started_ns: Option<i64>,
    steady: bool,
    maximum: usize,
    now_ns: i64,
    epoch: &'a str,
    catalog: &'a Declarations,
    pool: &'a DescriptorPool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Serve One Page. A Reply That Fits One Page Holds No View, So Live Refreshes Never Evict Paged Reads: Only a Reply
/// Spanning Pages Is Continued, and Any Other Cut Asks a Later `at` Read to Resynchronize.
#[tracing::instrument(level = "debug", name = "plot.operation", skip_all)]
pub async fn handle(context: &Context, request: SnapshotsListRequest) -> Result<SnapshotsListResponse> {
    host::complete(ID, context.settings.read_timeout, read(context, request)).await
}

/// Read One Page Without a Deadline, for a Watch That Reports a Slow Read as How Far Behind It Is.
pub(super) async fn read(context: &Context, request: SnapshotsListRequest) -> Result<SnapshotsListResponse> {
    views::continuation(request.page.as_ref(), request.at.as_ref())?;
    let key = format!(
        "plots/{}",
        views::hex(&paging::bytes(&SnapshotsListRequest {
            requests: request.requests.clone(),
            ..Default::default()
        }))
    );
    let executions = request.requests.iter().filter_map(|request| request.scope.as_ref()?.execution_id.as_deref()).collect::<BTreeSet<_>>();
    let scope = if executions.len() == 1
        && request.requests.iter().all(|request| request.scope.as_ref().is_some_and(|scope| scope.execution_id.is_some()))
    {
        Scope::Execution(executions.first().unwrap()).identifier()?
    } else {
        Scope::Root(&context.host.identity().backend_id).identifier()?
    };
    let page = request.page.as_ref();
    let (saved, cut, view) = views::resolve(context, scope, &key, request.at.as_ref(), |cut_bytes| async move {
        let reply = SnapshotsListResponse {
            envelopes: snapshots(
                Some(context),
                &context.host.store(),
                request.requests,
                context.settings.page_items,
                context.host.now_ns(),
                &context.host.identity().epoch,
                Some(views::page_bytes(page, context.settings.message_bytes, cut_bytes).saturating_sub(12)),
            )
            .await?,
            ..Default::default()
        };
        Ok(reply)
    })
    .await?;
    let (envelopes, next_page_token) =
        views::page(saved.envelopes, &cut, page, context.settings.page_items, context.settings.message_bytes)?;
    if let Some(view) = view
        && !next_page_token.is_empty()
    {
        view.retain(context);
    }
    host::bounded_reply(
        context,
        SnapshotsListResponse {
            envelopes,
            resolved_at: Some(cut),
            next_page_token,
        },
    )
}

/// Serve Plot Responses at Their Cut, or at the Accepted Frontier While Their Execution Takes Data.
pub async fn snapshots(
    context: Option<&Context>, store: &Store, requests: Vec<PlotRequest>, maximum: usize, now_ns: i64, epoch: &str,
    message_bytes: Option<usize>,
) -> Result<Vec<PlotEnvelope>> {
    let (store, _cancellation) = {
        let _span = tracing::debug_span!("plot.session").entered();
        store.read_session()?
    };
    let bounds = Bounds { maximum, now_ns, epoch, message_bytes };
    batch(context, &store, requests, None, bounds).await
}

/// Capture Complete Plot Responses at a Fixed Cut Without Live Reply Coarsening.
pub async fn snapshots_at(
    store: &Store, cut: &ExecutionCut, requests: Vec<PlotRequest>, maximum: usize, now_ns: i64, epoch: &str,
) -> Result<Vec<PlotEnvelope>> {
    let bounds = Bounds {
        maximum,
        now_ns,
        epoch,
        message_bytes: None,
    };
    batch(None, store, requests, Some(cut), bounds).await
}

/* === Private Functions === */

pub(crate) async fn batch(
    context: Option<&Context>, store: &Store, requests: Vec<PlotRequest>, fixed: Option<&ExecutionCut>, bounds: Bounds<'_>,
) -> Result<Vec<PlotEnvelope>> {
    let Bounds { maximum, now_ns, epoch, message_bytes } = bounds;
    let mut cycles = BTreeMap::new();
    let mut pending =
        requests.iter().enumerate().map(|(index, request)| (index, request.max_points.unwrap_or(DEFAULT_POINTS))).collect::<Vec<_>>();
    let mut replies = vec![PlotEnvelope::default(); requests.len()];
    let mut steady = true;
    while !pending.is_empty() {
        let mut work = Vec::new();
        let mut groups = Vec::new();
        for (index, points) in pending.drain(..) {
            let request = &requests[index];
            let group = if let Some(scope) = request.scope.as_ref().filter(|scope| scope.execution_id.is_none()) {
                let cycle = scope
                    .cycle_id
                    .as_ref()
                    .filter(|cycle| !cycle.is_empty())
                    .ok_or_else(|| Error::Invalid("Query Plot: Select a Cycle".into()))?;
                if fixed.is_some()
                    || scope.template_id.as_deref().is_none_or(str::is_empty)
                    || scope.origin.is_some()
                    || scope.session_id.is_some()
                    || scope.criterion_id.is_some()
                    || scope.suite_id.is_some()
                    || points == 0
                {
                    return Err(Error::Invalid("Query Plot: Select a Template in the Cycle and a Positive Display Resolution".into()));
                }
                if !cycles.contains_key(cycle) {
                    let mut rows = store.cycle_rows(cycle)?;
                    if let Some(context) = context
                        && rows.iter().any(|row| row.label.trim().is_empty())
                    {
                        crate::host::documents::current::cycle_plan(context, cycle, &mut rows).await?;
                    }
                    cycles.insert(cycle, rows);
                }
                Some(overlay::Overlay::expand(store, request, &cycles[cycle], points, &mut work)?)
            } else {
                projection::execution_scope(request.scope.as_ref())?;
                let mut run = request.clone();
                if points != request.max_points.unwrap_or(DEFAULT_POINTS) {
                    run.max_points = Some(points);
                }
                work.push(run);
                None
            };
            groups.push((index, points, group));
        }
        let mut output = query(store, work, fixed, steady, maximum, now_ns, epoch).await?.into_iter();
        for (index, points, group) in groups {
            let request = &requests[index];
            let runs = group.as_ref().map_or(1, |group| group.labels.len().max(1)) as u64;
            let mut envelope = match group {
                Some(group) => group.merge(request, epoch, &mut output)?,
                None => output.next().unwrap(),
            };
            envelope.selection = Sha256::digest(request.encode_to_vec()).iter().map(|byte| format!("{byte:02x}")).collect();
            let size = envelope.encoded_len();
            if message_bytes.is_some_and(|limit| 1 + prost::length_delimiter_len(size) + size > limit) {
                let minimum = runs * if request.plot_type() == PlotKind::Xy { 1 } else { 4 };
                if points <= minimum || request.technique == Downsample::Raw as i32 {
                    return Err(Error::Bound("Query Plot: Narrow the Window or Select Fewer Runs to Fit the Reply Byte Bound".into()));
                }
                // Steady Bins Hold More Points Than Requested. Give Those Up Before Any Detail.
                let series = steady && matches!(request.plot_type(), PlotKind::Unspecified | PlotKind::TimeSeries);
                let execution = request.scope.as_ref().and_then(|scope| scope.execution_id.as_deref());
                let open = match execution.filter(|_| series) {
                    Some(execution) => store.metadata(execution)?.state == ExecutionState::Open,
                    None => false,
                };
                pending.push((index, if open { points } else { (points / 2).max(minimum) }));
            } else {
                replies[index] = envelope;
            }
        }
        steady = false;
    }
    Ok(replies)
}

async fn query(
    store: &Store, requests: Vec<PlotRequest>, fixed: Option<&ExecutionCut>, steady: bool, maximum: usize, now_ns: i64, epoch: &str,
) -> Result<Vec<PlotEnvelope>> {
    let mut sources = BTreeMap::new();
    let mut selections = BTreeMap::new();
    let mut work = Vec::new();
    let mut placements = Vec::new();
    for request in &requests {
        let execution = request.scope.as_ref().unwrap().execution_id.as_deref().unwrap();
        if !sources.contains_key(execution) {
            let cut = match fixed {
                Some(cut) if cut.execution.identifier == execution => cut.clone(),
                Some(_) => return Err(Error::Invalid("Capture Plots: Keep Every Plot Within Its Execution Cut".into())),
                None => store.metadata(execution)?,
            };
            let catalog = {
                let _span = tracing::debug_span!("plot.schema").entered();
                store.frozen_catalog(&cut.execution.catalog)?
            };
            let pool = catalog
                .pool
                .clone()
                .ok_or_else(|| Error::Precondition("Query Plot: Restore the Frozen Stream Descriptors".into()))?
                .map_err(Error::Precondition)?;
            // Imported Data Has No Run Whose Start It Could Count From.
            let started_ns = match cut.execution.origin.as_ref().and_then(|origin| origin.kind.as_ref()) {
                Some(origin::Kind::PluginRun(_)) => store.execution_started(execution)?,
                _ => None,
            };
            sources.insert(execution.to_owned(), Arc::new(PlotSource { cut, started_ns, catalog, pool }));
        }
        let source = sources[execution].clone();
        if request.scope.as_ref().and_then(|scope| scope.cycle_id.as_ref()).is_some_and(|cycle| *cycle != source.cut.execution.cycle) {
            return Err(Error::Invalid("Query Plot: Select an Execution in Its Own Cycle".into()));
        }
        if let Some(at) = &request.at {
            let history = History {
                store: store.identity().into(),
                epoch: execution.into(),
            };
            if at.positions.len() != 1
                || !at.revisions.is_empty()
                || at.positions[0].history.as_ref() != Some(&history)
                || at.positions[0].sequence > source.cut.frontier
            {
                return Err(Error::Invalid("Query Plot: Refresh the Document's Evidence Cut for This Backend".into()));
            }
        }
        let mut shape = request.clone();
        shape.plot_id = None;
        let key = shape.encode_to_vec();
        let index = *selections.entry(key).or_insert_with(|| {
            let index = work.len();
            work.push((request.clone(), source));
            index
        });
        placements.push(index);
    }
    let capacity = thread::available_parallelism().map_or(1, |threads| threads.get()).min(work.len());
    let capturing = fixed.is_some();
    let mut output = vec![None; work.len()];
    let mut pending = work.into_iter().enumerate();
    let mut workers = JoinSet::new();
    loop {
        while workers.len() < capacity {
            let Some((index, (request, source))) = pending.next() else {
                break;
            };
            let store = store.clone();
            let epoch = epoch.to_owned();
            let span = tracing::Span::current();
            let dispatch = dispatcher::get_default(Clone::clone);
            workers.spawn_blocking(move || -> Result<_> {
                let _dispatch = dispatcher::set_default(&dispatch);
                let reader = store.independent_projection()?;
                let _entered = span.enter();
                let started = Instant::now();
                let query =
                    tracing::debug_span!("plot.query", kind = request.plot_type, plot = ?request.plot_id, samples = tracing::field::Empty);
                let _query = query.enter();
                let mut cut = source.cut.clone();
                if let Some(at) = &request.at {
                    cut.frontier = at.positions[0].sequence;
                }
                let envelope = snapshot_prepared(
                    PlotRead {
                        store: &reader,
                        cut: &cut,
                        started_ns: source.started_ns,
                        steady,
                        maximum,
                        now_ns,
                        epoch: &epoch,
                        catalog: &source.catalog.declarations,
                        pool: &source.pool,
                    },
                    &request,
                )?;
                query.record("samples", envelope.diagnostics.as_ref().map_or(0, |value| value.raw_point_count));
                if capturing {
                    tracing::debug!(
                        elapsed_ms = started.elapsed().as_secs_f64() * 1000.0,
                        samples = envelope.diagnostics.as_ref().map_or(0, |value| value.raw_point_count),
                        stream = request.stream,
                        kind = request.plot_type,
                        plot = ?request.plot_id,
                        "Report Plot"
                    );
                }
                Ok((index, envelope))
            });
        }
        let Some(result) = workers.join_next().await else {
            break;
        };
        let (index, envelope) =
            result.map_err(|source| Error::Unavailable(format!("Query Plot: Restart After the Query Worker Failed: {source}")))??;
        output[index] = Some(envelope);
    }
    requests
        .into_iter()
        .zip(placements)
        .map(|(request, index)| {
            let mut envelope = output[index].as_ref().unwrap().clone();
            envelope.plot_id = request.plot_id.clone().unwrap_or_else(|| request.stream.clone());
            Ok(envelope)
        })
        .collect()
}

fn contour_bins(request: &PlotRequest, limit: usize, samples: u64) -> (usize, usize) {
    // Reserve the axes and colour bar, using the standard panel height for frozen reports.
    let bins = dokime_storage::default_bins(samples).min((limit as f64).sqrt() as usize);
    let columns = (request.panel_width.unwrap_or(420).saturating_sub(120) as usize / 10).clamp(1, bins);
    let rows = (request.panel_height.unwrap_or(300).saturating_sub(100) as usize / 10).clamp(1, bins);
    (columns, rows)
}

fn snapshot_prepared(read: PlotRead<'_>, request: &PlotRequest) -> Result<PlotEnvelope> {
    let PlotRead {
        store,
        cut,
        started_ns,
        steady,
        maximum,
        now_ns,
        epoch,
        catalog,
        pool,
    } = read;
    // A Sealed Execution's Plot Never Changes, So It Is Generated at Its Seal and Every Read Shares One Retained View.
    let now_ns = match (cut.state, cut.execution.sealed_at.as_ref()) {
        (ExecutionState::Sealed, Some(sealed)) => sealed.seconds.saturating_mul(1_000_000_000).saturating_add(i64::from(sealed.nanos)),
        _ => now_ns,
    };
    let execution = cut.execution.identifier.as_str();
    let original = request;
    request.validate_plot_options().map_err(Error::Invalid)?;
    let selected = store.plot_selection(cut, request)?;
    let request = &selected.request;
    let stream = request.stream.as_str();
    let descriptor = if stream.is_empty() {
        None
    } else {
        let declaration = catalog
            .streams
            .iter()
            .find(|declaration| declaration.id == stream)
            .ok_or_else(|| Error::Invalid(format!("Query Plot: Select a Declared Stream {stream}")))?;
        Some(
            pool.get_message_by_name(&declaration.row)
                .ok_or_else(|| Error::Precondition("Query Plot: Restore the Frozen Row Descriptor".into()))?,
        )
    };
    let kind = PlotKind::try_from(request.plot_type).map_err(|_| Error::Invalid("Query Plot: Select a Declared Plot Kind".into()))?;
    let mut fields = if request.y_expressions.is_empty() && !stream.is_empty() { request.y_keys.clone() } else { Vec::new() };
    let mut aggregates = BTreeMap::<String, Vec<(Aggregate, f64)>>::new();
    for expression in &request.y_expressions {
        match expression.kind.as_ref() {
            Some(data_expression::Kind::Stream(reference)) if reference.identifier == stream => fields.push(reference.field.clone()),
            Some(data_expression::Kind::Aggregate(expression)) => {
                let Some(data_expression::Kind::Stream(reference)) = expression.input.as_ref().and_then(|input| input.kind.as_ref()) else {
                    return Err(Error::Invalid("Query Plot: Aggregate a Numeric Stream Column".into()));
                };
                if reference.identifier != stream {
                    return Err(Error::Invalid("Query Plot: Select Columns from One Stream".into()));
                }
                fields.push(reference.field.clone());
                let reducer = Aggregate::try_from(expression.kind)
                    .map_err(|_| Error::Invalid("Query Plot Aggregate: Select a Declared Reducer".into()))?;
                aggregates.entry(reference.field.clone()).or_default().push((reducer, expression.percentile));
            }
            _ => return Err(Error::Invalid("Query Plot: Select Numeric Columns from the Requested Stream".into())),
        }
    }
    if fields.is_empty()
        && kind == PlotKind::Histogram
        && let Some(data_expression::Kind::Stream(reference)) =
            request.x_expression.as_ref().and_then(|expression| expression.kind.as_ref())
        && reference.identifier == stream
    {
        fields.push(reference.field.clone());
    }
    if fields.is_empty()
        && let Some(descriptor) = &descriptor
    {
        fields.extend(
            descriptor
                .fields()
                .filter(|field| !field.is_list() && !field.is_map() && numeric(&field.kind()))
                .map(|field| field.name().to_owned()),
        );
    }
    fields.sort();
    fields.dedup();
    for field in &fields {
        if !selected.projected.contains(field)
            && descriptor
                .as_ref()
                .and_then(|descriptor| descriptor.get_field_by_name(field))
                .is_none_or(|field| field.is_list() || field.is_map() || !numeric(&field.kind()))
        {
            return Err(Error::Invalid(format!("Query Plot: Select a Declared Numeric Scalar Field {stream}.{field}")));
        }
    }
    if fields.is_empty() {
        return Err(Error::Invalid("Query Plot: Select at Least One Numeric Field".into()));
    }

    let technique = Downsample::try_from(request.technique)
        .map_err(|_| Error::Invalid("Query Plot: Select a Declared Downsampling Technique".into()))?;
    if request.max_points == Some(0) {
        return Err(Error::Invalid("Query Plot: Select a Positive Display Resolution".into()));
    }
    if !request.filters.is_empty() {
        return Err(Error::Invalid("Query Plot: Select an Unfiltered Stream Window".into()));
    }
    if request.z_stream.as_ref().is_some_and(|selected| selected != stream) {
        return Err(Error::Invalid("Query Plot: Select Coordinate Columns from One Stream".into()));
    }
    if request.panel_width == Some(0) || request.panel_height == Some(0) {
        return Err(Error::Invalid("Query Plot: Supply Positive Panel Dimensions".into()));
    }
    let temporal = matches!(kind, PlotKind::Unspecified | PlotKind::TimeSeries | PlotKind::Xy | PlotKind::Trajectory);
    if !aggregates.is_empty()
        && (!matches!(kind, PlotKind::Bar | PlotKind::Pie)
            || request.y_expressions.iter().any(|expression| !matches!(expression.kind, Some(data_expression::Kind::Aggregate(_)))))
    {
        return Err(Error::Invalid(
            "Query Plot Aggregate: Select Only Aggregate Expressions in a Bar or Pie Plot Until Other Aggregate Variants Are Served".into(),
        ));
    }
    let field_reference = |expression: Option<&DataExpression>, fallback: Option<&str>| -> Result<Option<String>> {
        match expression.and_then(|expression| expression.kind.as_ref()) {
            Some(data_expression::Kind::Stream(reference)) if reference.identifier == stream => Ok(Some(reference.field.clone())),
            None => Ok(fallback.filter(|_| !stream.is_empty()).map(str::to_owned)),
            _ => Err(Error::Invalid("Query Plot: Select Coordinate Columns from the Requested Stream".into())),
        }
    };
    let x = field_reference(request.x_expression.as_ref(), request.x_key.as_deref())?;
    let group = field_reference(request.series_by_expression.as_ref(), request.series_by.as_deref())?;
    let z = field_reference(request.z_expression.as_ref(), request.z_field.as_deref())?;
    if !request.color_expressions.is_empty() && request.color_expressions.len() != request.y_expressions.len() {
        return Err(Error::Invalid("Query Plot: Supply One Colour Expression per Y Expression".into()));
    }
    let mut colors = BTreeMap::new();
    for (expression, color) in request.y_expressions.iter().zip(&request.color_expressions) {
        let reference = match expression.kind.as_ref() {
            Some(data_expression::Kind::Aggregate(aggregate)) => aggregate.input.as_ref().and_then(|input| input.kind.as_ref()),
            kind => kind,
        };
        if let (Some(data_expression::Kind::Stream(reference)), Some(color)) = (reference, field_reference(Some(color), None)?) {
            colors.insert(reference.field.clone(), color);
        }
    }
    let cell = field_reference(request.cell_expression.as_ref(), None)?;
    let facet = field_reference(request.facet_expression.as_ref(), None)?;
    // An Unfiltered, Ungrouped Time Series Reads Each Other Stream's Line From That Stream's Own Rows and Previews,
    // Never Projected Onto the First Stream's Rows Through Its Whole History.
    let split = matches!(kind, PlotKind::TimeSeries | PlotKind::Unspecified) && group.is_none() && original.filters.is_empty();
    let source = |field: &str| -> (String, String) {
        match selected.direct.get(field).filter(|_| split) {
            Some(reference) => (reference.identifier.clone(), reference.field.clone()),
            None => (stream.to_owned(), field.to_owned()),
        }
    };
    if request.hole.is_some_and(|hole| !hole.is_finite() || !(0.0..1.0).contains(&hole)) {
        return Err(Error::Invalid("Query Pie: Choose a Hole Fraction in [0, 1)".into()));
    }
    if request.pareto && (kind != PlotKind::Bar || request.arrangement.is_some() || group.is_some()) {
        return Err(Error::Invalid("Query Pareto: Select One Ungrouped Bar Series".into()));
    }
    let traces = if aggregates.is_empty() { fields.len() } else { request.y_expressions.len() };
    if request.arrangement.is_some() && (kind != PlotKind::Bar || (group.is_none() && traces < 2)) {
        return Err(Error::Invalid("Query Grouped Bars: Select a Series Column".into()));
    }
    if request.xy_interval.is_some() && (kind != PlotKind::Xy || request.xy_interval != Some(XyInterval::Sigma as i32)) {
        return Err(Error::Invalid("Query XY Intervals: Select Sigma on an XY Plot".into()));
    }
    if traces != 1 && (matches!(kind, PlotKind::Pie | PlotKind::Contour | PlotKind::GridChart | PlotKind::HeatStrip) || request.pareto) {
        return Err(Error::Invalid("Query Plot: Select Exactly One Value Column for This Kind".into()));
    }
    let requested = usize::try_from(request.max_points.unwrap_or(DEFAULT_POINTS))
        .map_err(|_| Error::Invalid("Query Plot: Select a Display Resolution Within This Host's Address Range".into()))?;
    let display = if kind == PlotKind::Xy {
        requested
    } else if temporal {
        requested.max(4)
    } else {
        request.panel_width.map(|width| width as usize * 4).unwrap_or(requested).min(requested).max(4)
    };
    let bins = NonZeroUsize::new(request.panel_width.map(|width| width as usize).unwrap_or(display / 4).min(display / 4).max(1)).unwrap();
    let (after, through) =
        store.step_range(execution, request.scope.as_ref().and_then(|scope| scope.step_id.as_deref()).unwrap_or_default(), cut.frontier)?;
    // A Historical Cut Needs Its Own Exact Statistics, Even on the First Read After Reconnect.
    let live = cut.state == ExecutionState::Open && through == store.accepted_frontier(execution)?;
    let field_bounds =
        |stream: &str, field: &str| match live.then(|| store.live_bounds(execution, stream, field, through)).transpose()?.flatten() {
            Some(bounds) => Ok::<_, Error>(bounds),
            None => Ok(store.numeric_bounds(execution, stream, field, through)?),
        };
    let overlay = request.scope.as_ref().is_some_and(|scope| scope.template_id.is_some());
    let elapsed = overlay && matches!(kind, PlotKind::TimeSeries | PlotKind::Unspecified);
    let viewport = request.viewport.as_ref().filter(|_| matches!(kind, PlotKind::TimeSeries | PlotKind::Unspecified | PlotKind::HeatStrip));
    let mut origin = 0;
    let (start_ns, end_ns) = if let Some(viewport) = viewport.filter(|_| !elapsed) {
        (ns(viewport.from)?, ns(viewport.to)?)
    } else {
        let bounds = if kind == PlotKind::HeatStrip || (elapsed && !split) {
            store.plot_source_bounds(cut, after, through)?
        } else {
            let mut sources = fields
                .iter()
                .filter(|field| !selected.projected.contains(*field) || (split && selected.direct.contains_key(*field)))
                .map(|field| source(field))
                .collect::<Vec<_>>();
            sources.dedup_by(|left, right| left.0 == right.0);
            if sources.len() > 1 {
                let mut bounds = None::<(i64, i64)>;
                for (stream, field) in sources {
                    if let Some((start, end)) = field_bounds(&stream, &field)? {
                        bounds = Some(bounds.map_or((start, end), |(from, to)| (from.min(start), to.max(end))));
                    }
                }
                bounds
            } else {
                // Projected Values Lie on the Stream's Own Rows, So Its Own X Bounds Them Without a Join.
                let own = x.as_deref().filter(|field| {
                    !selected.projected.contains(*field)
                        && descriptor
                            .as_ref()
                            .and_then(|descriptor| descriptor.get_field_by_name(field))
                            .is_some_and(|field| !field.is_list() && !field.is_map() && numeric(&field.kind()))
                });
                let (stream, field) = sources.pop().unwrap_or_else(|| source(own.unwrap_or(&fields[0])));
                field_bounds(&stream, &field)?
            }
        }
        .unwrap_or((0, 0));
        if elapsed {
            origin = bounds.0;
        }
        if let Some(viewport) = viewport {
            (origin.saturating_add(ns(viewport.from)?), origin.saturating_add(ns(viewport.to)?))
        } else if let Some(window_s) = request.window_s {
            if !window_s.is_finite() || window_s < 0.0 {
                return Err(Error::Invalid("Query Plot: Choose a Finite Nonnegative Time Window".into()));
            }
            (bounds.0.max(bounds.1.saturating_sub(ns(window_s)?)), bounds.1)
        } else {
            bounds
        }
    };
    if start_ns > end_ns {
        return Err(Error::Invalid("Query Plot: Choose Increasing Viewport Bounds".into()));
    }
    let resolution = ((i128::from(end_ns) - i128::from(start_ns) + 1 + bins.get() as i128 - 1) / bins.get() as i128).max(1) as u64;
    let seconds = |at: i64| (at as i128 - origin as i128) as f64 / 1e9;
    let mut payload = PlotPayload {
        stream: stream.to_owned(),
        x_key: x.clone().unwrap_or_else(|| "timestamp".into()),
        series_by: group.clone(),
        max_points: display as u64,
        window_s: request.window_s,
        generated_at: projection::timestamp(now_ns).to_string(),
        run_started_at: started_ns.map(|at| projection::timestamp(at).to_string()),
        bucket_width_s: Some(resolution as f64 / 1e9),
        bucket_window: Some(PlotWindow {
            from: seconds(start_ns),
            to: seconds(end_ns),
        }),
        ..Default::default()
    };
    let mut frame = PlotFrame {
        mode: Some(PlotCartesianMode::Faceted as i32),
        ..Default::default()
    };
    let mut examined = 0;
    let mut warnings = Vec::new();
    let mut histograms = Vec::new();
    let mut boxes = Vec::new();
    let mut intervals = Vec::new();
    let mut statistics = PlotStatistics::default();
    let frozen = store.frozen_catalog(&cut.execution.catalog)?;
    let template = cut.execution.template();
    let field_unit = |field: &str| {
        let plain = || frozen.unit(template, &FieldReference::new(stream).field(field));
        selected.fields.get(field).map_or_else(plain, |expression| frozen.unit(template, expression))
    };
    let x_unit = x.as_deref().map(field_unit).unwrap_or_default();
    payload.x_unit.clone_from(&x_unit);
    payload.z_unit = z.as_deref().map(field_unit).unwrap_or_default();
    let multiple = fields.len() > 1;
    let declared = request
        .histogram
        .as_ref()
        .and_then(|h| h.unit.as_deref())
        .filter(|u| !u.is_empty())
        .or(request.unit.as_deref())
        .unwrap_or_default();
    for field in fields {
        let measured = field_unit(if kind == PlotKind::Contour { z.as_deref().unwrap_or(&field) } else { &field });
        let reductions = aggregates.get(&field).map_or(&[][..], Vec::as_slice);
        let reduction = |index: usize| reductions.get(index % reductions.len().max(1)).copied();
        let unit = if request.reduction == Some(Reduction::Count as i32) {
            ""
        } else if !declared.is_empty() && (!multiple || measured.is_empty()) {
            declared
        } else {
            &measured
        };
        let trace_unit = |index| if matches!(reduction(index), Some((Aggregate::Count, _))) { "" } else { unit };
        let display_unit = match request.fft.filter(|_| kind == PlotKind::FrequencySeries).map(|o| o.level_unit()) {
            Some(FrequencyLevelUnit::Db) => "dB",
            Some(FrequencyLevelUnit::Dbu) => "dBu",
            Some(FrequencyLevelUnit::Dbm) => "dBm",
            _ => unit,
        };
        let (window_stream, window_field) = source(&field);
        let window = NumericWindow {
            execution,
            stream: &window_stream,
            field: &window_field,
            after,
            through,
            start_ns,
            end_ns,
            bins,
            steady: steady && !overlay && cut.state == ExecutionState::Open,
        };

        let summarize = |window, mut summary| -> Result<_> {
            if let Some(bounds) = request.summary_window {
                let (from, to) = (origin.saturating_add(ns(bounds.from)?), origin.saturating_add(ns(bounds.to)?));
                if from > to {
                    return Err(Error::Invalid("Query Plot Summary: Choose Increasing Source-Time Bounds".into()));
                }
                if (from, to) != (start_ns, end_ns) {
                    summary = store.series_summary(&NumericWindow { start_ns: from, end_ns: to, ..window })?;
                }
            }
            Ok(summary)
        };
        let histogram = |statistics: &mut PlotStatistics, window, limit: usize, live: bool| -> Result<_> {
            let bins = request.histogram.as_ref().map_or(0, |h| h.bins as usize).min(limit);
            let h = match live.then(|| store.live_histogram_window(window, bins)).transpose()?.flatten() {
                Some(h) => h,
                None => store.histogram_window(window, bins)?,
            };
            stats::histogram(statistics, unit, &h);
            Ok(h.series)
        };
        let mut column_groups = None;
        let frame_start = frame.series.len();
        let count = if let Some(group_field) = group
            .as_deref()
            .filter(|_| matches!(kind, PlotKind::TimeSeries | PlotKind::Unspecified | PlotKind::Histogram | PlotKind::BoxPlot))
        {
            let groups = store.plot_group_values(window, group_field, (display / 4).max(1))?;
            let mut total = 0;
            let mut counts = Vec::new();
            let within_budget =
                matches!(kind, PlotKind::TimeSeries | PlotKind::Unspecified) && store.time_series_window(window)?.2 <= display as u64;
            let group_display = if within_budget { display } else { (display / groups.len().max(1)).max(4) };
            for group in groups {
                store.select_plot_group(Some(&group))?;
                let label = group.label.clone();
                let group_window = NumericWindow {
                    bins: NonZeroUsize::new((group_display / 4).max(1)).unwrap(),
                    ..window
                };
                let count = if kind == PlotKind::Histogram {
                    let mut histogram = histogram(&mut statistics, group_window, group_display, false)?;
                    histogram.key = format!("{field}/{label}");
                    let count = histogram.count;
                    histograms.push(histogram);
                    count
                } else if kind == PlotKind::BoxPlot {
                    let (mut summary, outliers) = store.box_window(group_window, group_display.saturating_sub(1))?;
                    stats::boxes(&mut statistics, unit, &summary, Some(outliers));
                    summary.key = format!("{field}/{label}");
                    summary.label = label.clone();
                    let count = summary.count;
                    boxes.push(summary);
                    count
                } else {
                    let (column, summary, count) = store.sampled_time_series_window(group_window, technique, group_display)?;
                    stats::time(&mut statistics, unit, summarize(group_window, summary)?);
                    frame.point_count += column.y.len() as u64;
                    frame.series.push(column);
                    count
                };
                counts.push((label, count));
                total += count;
            }
            store.select_plot_group(None)?;
            column_groups = Some(counts);
            total
        } else if kind == PlotKind::Histogram {
            let mut histogram = histogram(&mut statistics, window, display, live)?;
            histogram.key = field.clone();
            let count = histogram.count;
            histograms.push(histogram);
            count
        } else if kind == PlotKind::BoxPlot {
            let (mut summary, outliers) = match live.then(|| store.live_box_window(window)).transpose()?.flatten() {
                Some(estimate) => (estimate, None),
                None => {
                    let (summary, n) = store.box_window(window, display.saturating_sub(1))?;
                    (summary, Some(n))
                }
            };
            stats::boxes(&mut statistics, unit, &summary, outliers);
            let estimated = outliers.is_none();
            summary.key = field.clone();
            summary.label = if estimated { format!("{field} (Estimated Until Sealed)") } else { field.clone() };
            if estimated {
                warnings.push(format!(
                    "{field}: Live Quartiles and Whiskers Lie Within One Histogram Bin; Outliers and Exact Values Follow the Seal"
                ));
            }
            let count = summary.count;
            boxes.push(summary);
            count
        } else if matches!(kind, PlotKind::Xy | PlotKind::Trajectory | PlotKind::Bar | PlotKind::Pie | PlotKind::Contour) {
            let x = x.as_deref().ok_or_else(|| Error::Invalid("Query Plot: Select an X Coordinate or Category Column".into()))?;
            let settings = KindWindow {
                window,
                x: Some(x),
                z: z.as_deref(),
                color: colors.get(&field).map(String::as_str),
                group: group.as_deref(),
                limit: display,
            };
            if request.xy_interval.is_some() {
                let options = request.interval.unwrap_or(PlotIntervalOptions {
                    bin_width: 1.0,
                    sigma: 1.0,
                    clip_to_observed: false,
                });
                let (analysis, paths) = store.sigma_window(settings, options)?;
                let count = paths.values().map(|p| p.count).sum();
                column_groups = Some(
                    paths
                        .into_iter()
                        .map(|(group, p)| {
                            stats::path(&mut statistics, &x_unit, unit, &p);
                            (group, p.count)
                        })
                        .collect(),
                );
                intervals.extend(analysis.series);
                count
            } else if kind == PlotKind::Contour {
                if z.is_none() {
                    return Err(Error::Invalid("Query Contour: Select a Numeric Z Column".into()));
                }
                let (columns, rows) = contour_bins(request, display, u64::MAX);
                let (grid, count, cells) = store.contour_scaled_window(
                    KindWindow {
                        window: NumericWindow {
                            bins: NonZeroUsize::new(columns).unwrap(),
                            ..window
                        },
                        limit: columns * rows,
                        ..settings
                    },
                    request.viewport.as_ref(),
                    request.y_viewport.as_ref(),
                    request.reduction.and_then(|value| Reduction::try_from(value).ok()).unwrap_or(Reduction::Mean),
                    request.x_scale == AxisScale::Log as i32,
                    request.y_scale == AxisScale::Log as i32,
                )?;
                stats::cells(&mut statistics, unit, cells.into_iter());
                payload.analysis = Some(PlotAnalysis {
                    result: Some(PlotAnalysisResult {
                        kind: Some(plot_analysis_result::Kind::Contour(grid)),
                    }),
                });
                count
            } else {
                let (mut series, count, groups) = if matches!(kind, PlotKind::Bar | PlotKind::Pie) {
                    store.category_window(settings, reductions, kind == PlotKind::Pie || request.pareto)?
                } else {
                    let (read, paths) = store.cartesian_window(settings)?;
                    for path in paths.values() {
                        stats::path(&mut statistics, &x_unit, unit, path);
                    }
                    read
                };
                if request.pareto {
                    for column in &mut series.series {
                        order_categories(column)?;
                    }
                }
                if kind == PlotKind::Bar {
                    for (i, column) in series.series.iter().enumerate() {
                        stats::bar(&mut statistics, trace_unit(i), column)?;
                    }
                }
                column_groups = Some(groups);
                frame.point_count += series.point_count;
                frame.series.extend(series.series);
                count
            }
        } else if kind == PlotKind::HeatStrip {
            let reduction = request
                .reduction
                .map(Reduction::try_from)
                .transpose()
                .map_err(|_| Error::Invalid("Query Heat Strip: Select Last, Max, Mean or Count".into()))?
                .unwrap_or(Reduction::Last);
            let (series, count, groups) = store.heat_strip_window(
                KindWindow {
                    window,
                    x: cell.as_deref(),
                    z: None,
                    color: None,
                    group: facet.as_deref(),
                    limit: display,
                },
                reduction,
            )?;
            // Playback statistics describe all valid cells at the latest instant.
            for column in &series.series {
                let latest = column.instants.last();
                stats::cells(
                    &mut statistics,
                    unit,
                    column.instants.iter().zip(&column.y).filter_map(|(at, v)| (Some(at) == latest).then_some(v.value).flatten()),
                );
            }
            column_groups = Some(groups);
            frame.point_count += series.point_count;
            frame.series.extend(series.series);
            count
        } else if kind == PlotKind::GridChart {
            let grid =
                request.grid.as_ref().ok_or_else(|| Error::Invalid("Query Grid Chart: Supply Row, Column and Frame Bindings".into()))?;
            let row = field_reference(grid.row.as_ref(), None)?;
            let column = field_reference(grid.column.as_ref(), None)?;
            let instant = field_reference(grid.frame.as_ref(), None)?;
            let reduction = request
                .reduction
                .and_then(|value| Reduction::try_from(value).ok())
                .ok_or_else(|| Error::Invalid("Query Grid Chart: Select an Explicit Reducer".into()))?;
            let (frames, count) = store.grid_window(
                KindWindow {
                    window,
                    x: row.as_deref(),
                    z: column.as_deref(),
                    color: None,
                    group: instant.as_deref(),
                    limit: display,
                },
                grid,
                reduction,
            )?;
            stats::cells(
                &mut statistics,
                unit,
                frames.frames.last().into_iter().flat_map(|f| f.values.iter().zip(&f.valid)).filter_map(|(&v, &valid)| valid.then_some(v)),
            );
            payload.analysis = Some(PlotAnalysis {
                result: Some(PlotAnalysisResult {
                    kind: Some(plot_analysis_result::Kind::GridChart(frames)),
                }),
            });
            count
        } else if kind == PlotKind::FrequencySeries {
            let options = request.fft.unwrap_or_default();
            let (column, count, spectrum) = store.spectrum_window(
                KindWindow {
                    window,
                    x: None,
                    z: None,
                    color: None,
                    group: None,
                    limit: SPECTRUM_SAMPLES,
                },
                &options,
            )?;
            frame.point_count += column.y.len() as u64;
            frame.series.push(column);
            stats::spectrum(&mut statistics, unit, spectrum);
            payload.x_key = "frequency".into();
            payload.bucket_width_s = None;
            count
        } else {
            let (column, summary, count) =
                match live.then(|| store.live_time_series_window(window, technique, display)).transpose()?.flatten() {
                    Some(read) => read,
                    None => store.sampled_time_series_window(window, technique, display)?,
                };
            stats::time(&mut statistics, unit, summarize(window, summary)?);
            frame.point_count += column.y.len() as u64;
            frame.series.push(column);
            count
        };
        examined += count;
        if let Some(groups) = column_groups {
            for (index, (group, raw_points)) in groups.into_iter().enumerate() {
                let served = if temporal {
                    frame.series.get(frame_start + index).map_or(display as u64, |column| column.y.len() as u64)
                } else {
                    display as u64
                };
                let group = if reductions.len() > 1 {
                    let (kind, rank) = reduction(index).unwrap();
                    let name = if kind == Aggregate::Percentile { format!("P{rank}") } else { format!("{kind:?}") };
                    if group.is_empty() { name } else { format!("{group}/{name}") }
                } else {
                    group
                };
                payload.series.push(PlotSeries {
                    key: if group.is_empty() { field.clone() } else { format!("{field}/{group}") },
                    label: if group.is_empty() { field.clone() } else { group },
                    unit: Some(trace_unit(index).into()),
                    raw_points,
                    downsampled: raw_points > served,
                    ..Default::default()
                });
            }
        } else {
            let served = if temporal {
                frame.series.get(frame_start).map_or(display as u64, |column| column.y.len() as u64)
            } else {
                display as u64
            };
            payload.series.push(PlotSeries {
                key: field.clone(),
                color_unit: colors.get(&field).map(|color| field_unit(color)).unwrap_or_default(),
                label: field,
                unit: if kind == PlotKind::Contour { None } else { Some(display_unit.into()) },
                raw_points: count,
                downsampled: count > served,
                ..Default::default()
            });
        }
    }
    if kind == PlotKind::Histogram {
        payload.analysis = Some(PlotAnalysis {
            result: Some(PlotAnalysisResult {
                kind: Some(plot_analysis_result::Kind::Histogram(PlotHistogramAnalysis { series: histograms })),
            }),
        });
    } else if kind == PlotKind::BoxPlot {
        payload.analysis = Some(PlotAnalysis {
            result: Some(PlotAnalysisResult {
                kind: Some(plot_analysis_result::Kind::BoxPlot(PlotBoxSummaryAnalysis { series: boxes, total: examined })),
            }),
        });
    } else if request.xy_interval.is_some() {
        payload.analysis = Some(PlotAnalysis {
            result: Some(PlotAnalysisResult {
                kind: Some(plot_analysis_result::Kind::SigmaInterval(dokime_protocol::host::plots::PlotSigmaIntervalAnalysis {
                    series: intervals,
                })),
            }),
        });
    } else if payload.analysis.is_none() {
        if elapsed {
            for column in &mut frame.series {
                for (x, instant) in column.x.iter_mut().zip(&column.instants) {
                    let instant = instant
                        .parse::<prost_types::Timestamp>()
                        .map_err(|_| Error::Precondition("Read Time Series: Restore Its Source Instants".into()))?;
                    x.kind = Some(value::Kind::Number(seconds(
                        instant.seconds.saturating_mul(1_000_000_000).saturating_add(i64::from(instant.nanos)),
                    )));
                }
            }
        }
        if !overlay {
            overlay::finish_frame(&mut frame, request.plot_type)?;
        }
        payload.frame = Some(frame.clone());
    }
    if !request.marker_record_types.is_empty() {
        let records = dokime_storage::frozen_schemas(&cut.execution.catalog)?.records;
        let mut markers = BTreeMap::<u64, (PlotMarker, u64)>::new();
        // Only Marker Record Kinds Are Read, Each Through the Kind Index, Never the Execution's Whole Evidence.
        let kinds = store.evidence_kinds(execution)?.into_iter().filter(|kind| {
            kind.strip_prefix("record:")
                .is_some_and(|kind| request.marker_record_types.iter().any(|pattern| selection::matches(pattern, kind)))
        });
        for stored in kinds {
            let kind = &stored["record:".len()..];
            let title = records
                .iter()
                .find(|r| r.record_type == kind)
                .and_then(|r| r.metadata.as_ref())
                .map(|m| m.label.as_str())
                .filter(|s| !s.trim().is_empty() && *s != kind)
                .unwrap_or("Record");
            let mut cursor = after;
            loop {
                let page = store.evidence_page_of_kind(execution, &stored, cursor, through, NonZeroUsize::new(maximum).unwrap())?;
                let Some(last) = page.last() else { break };
                cursor = last.position;
                for evidence in page.iter().filter(|evidence| (start_ns..=end_ns).contains(&evidence.source_ns)) {
                    let bucket = ((evidence.source_ns as i128 - start_ns as i128).max(0) as u128 / resolution.max(1) as u128) as u64;
                    let marker = PlotMarker {
                        x: Some(Value {
                            kind: Some(value::Kind::Number(seconds(evidence.source_ns))),
                        }),
                        label: title.into(),
                        record_type: kind.into(),
                        color: String::new(),
                    };
                    let entry = markers.entry(bucket).or_insert((marker, 0));
                    entry.1 += 1;
                }
            }
        }
        payload.markers = markers
            .into_values()
            .take(display)
            .map(|(mut marker, count)| {
                if count > 1 {
                    marker.label = format!("{} ({count})", marker.label);
                }
                marker
            })
            .collect();
    }
    let point_count = if let Some(analysis) =
        payload.analysis.as_ref().and_then(|analysis| analysis.result.as_ref()).and_then(|result| result.kind.as_ref())
    {
        match analysis {
            plot_analysis_result::Kind::Histogram(histogram) => histogram.series.iter().map(|series| series.bins.len() as u64).sum(),
            plot_analysis_result::Kind::BoxPlot(boxes) => boxes.series.iter().map(|series| 1 + series.outliers.len() as u64).sum(),
            plot_analysis_result::Kind::Contour(grid) => grid.values.len() as u64,
            plot_analysis_result::Kind::GridChart(grid) => grid.frames.iter().map(|frame| frame.values.len() as u64).sum(),
            plot_analysis_result::Kind::SigmaInterval(sigma) => sigma.series.iter().map(|series| series.bins.len() as u64).sum(),
            _ => 0,
        }
    } else {
        frame.point_count
    };
    let bucketed = matches!(kind, PlotKind::Unspecified | PlotKind::TimeSeries)
        && !matches!(technique, Downsample::Raw | Downsample::Lttb)
        && point_count < examined;
    if !bucketed {
        payload.bucket_width_s = None;
    }
    if !temporal {
        payload.bucket_window = None;
    }
    let label = |key: &str| {
        let (field, suffix) = key.split_once('/').map_or((key, None), |(field, group)| (field, Some(group)));
        let label = selected.labels.get(field).map_or(field, |label| label.as_str());
        suffix.map_or_else(|| label.to_owned(), |group| format!("{label}/{group}"))
    };
    name_series(&mut payload, label, label);
    if !statistics.columns.is_empty() {
        debug_assert_eq!(statistics.rows.len(), payload.series.len());
        payload.statistics = Some(statistics);
    }
    if selected.projected.contains(&payload.x_key) {
        payload.x_key = original
            .x_expression
            .as_ref()
            .filter(|expression| !expression.label.is_empty())
            .map_or("X".into(), |expression| expression.label.clone());
    }
    if payload.series_by.as_ref().is_some_and(|group| selected.projected.contains(group)) {
        payload.series_by = Some(
            original
                .series_by_expression
                .as_ref()
                .filter(|expression| !expression.label.is_empty())
                .map_or("Group".into(), |expression| expression.label.clone()),
        );
    }
    Ok(PlotEnvelope {
        plot_id: request.plot_id.clone().unwrap_or_else(|| stream.to_owned()),
        revision: cut.frontier,
        epoch: epoch.into(),
        selection: String::new(),
        diagnostics: Some(PlotPayloadDiagnostics {
            series_count: payload.series.len() as u64,
            point_count,
            raw_point_count: examined,
            downsampled: examined > point_count,
            max_points: display as u64,
            window_s: request.window_s,
            examined_rows: examined,
            resolution_nanos: if bucketed { resolution } else { 0 },
        }),
        payload: Some(payload),
        warnings,
    })
}

/* === Private Functions === */

pub(super) fn name_series(payload: &mut PlotPayload, key: impl Fn(&str) -> String, label: impl Fn(&str) -> String) {
    for series in &mut payload.series {
        series.key = key(&series.key);
        series.label = label(&series.label);
    }
    if let Some(analysis) = payload.analysis.as_mut().and_then(|analysis| analysis.result.as_mut()).and_then(|result| result.kind.as_mut())
    {
        match analysis {
            plot_analysis_result::Kind::Histogram(histogram) => {
                for series in &mut histogram.series {
                    series.key = key(&series.key);
                }
            }
            plot_analysis_result::Kind::BoxPlot(boxes) => {
                for series in &mut boxes.series {
                    series.key = key(&series.key);
                    series.label = label(&series.label);
                }
            }
            plot_analysis_result::Kind::SigmaInterval(interval) => {
                for series in &mut interval.series {
                    series.key = key(&series.key);
                }
            }
            _ => (),
        }
    }
}

fn order_categories(column: &mut PlotColumn) -> Result<()> {
    if column.totals.len() != column.y.len() || column.x.len() != column.y.len() {
        return Err(Error::Invalid("Order Pareto Categories: Retain One Exact Total per Category".into()));
    }
    let totals = column
        .totals
        .iter()
        .map(|value| {
            let total = match value.kind.as_ref() {
                Some(value::Kind::Integer(value)) => ScalarValue::Signed(*value),
                Some(value::Kind::UnsignedInteger(value)) => ScalarValue::Unsigned(*value),
                Some(value::Kind::Number(value)) => ScalarValue::Float(*value),
                Some(value::Kind::Exact(value)) => {
                    let numerator = value
                        .numerator
                        .parse()
                        .map_err(|source| Error::Invalid(format!("Order Pareto Categories: Read the Exact Numerator: {source}")))?;
                    let denominator = value
                        .denominator
                        .parse::<u128>()
                        .ok()
                        .and_then(NonZeroU128::new)
                        .ok_or_else(|| Error::Invalid("Order Pareto Categories: Supply a Positive Exact Denominator".into()))?;
                    ScalarValue::Exact(ExactNumber::new(value.negative, numerator, denominator))
                }
                _ => return Err(Error::Invalid("Order Pareto Categories: Retain Numeric Totals".into())),
            };
            total.check().map_err(|source| Error::Invalid(format!("Order Pareto Categories: {source}")))?;
            Ok(total)
        })
        .collect::<Result<Vec<_>>>()?;
    if let Some(first) = totals.first() {
        for total in &totals {
            first.compare(total).map_err(|source| Error::Invalid(format!("Order Pareto Categories: {source}")))?;
        }
    }
    let mut indices = (0..totals.len()).collect::<Vec<_>>();
    indices.sort_by(|left, right| totals[*right].compare(&totals[*left]).unwrap());
    column.x = indices.iter().map(|index| column.x[*index].clone()).collect();
    column.y = indices.iter().map(|index| column.y[*index]).collect();
    column.totals = indices.iter().map(|index| column.totals[*index].clone()).collect();
    Ok(())
}

pub(crate) fn numeric(kind: &Kind) -> bool {
    matches!(
        kind,
        Kind::Double
            | Kind::Float
            | Kind::Int32
            | Kind::Sint32
            | Kind::Sfixed32
            | Kind::Int64
            | Kind::Sint64
            | Kind::Sfixed64
            | Kind::Uint32
            | Kind::Fixed32
            | Kind::Uint64
            | Kind::Fixed64
            | Kind::Bool
    )
}
fn ns(seconds: f64) -> Result<i64> {
    let nanos = seconds * 1e9;
    if !nanos.is_finite() || nanos < i64::MIN as f64 || nanos >= i64::MAX as f64 {
        return Err(Error::Invalid("Query Plot: Choose Finite Source-Time Bounds Within Range".into()));
    }
    Ok(nanos.round() as i64)
}

/* === Tests === */

#[test]
fn bins_follow_sample_count_and_available_space() {
    let mut request = PlotRequest::default();
    assert_eq!(contour_bins(&request, 4096, 250), (16, 16));
    request.panel_width = Some(640);
    request.panel_height = Some(300);
    assert_eq!(contour_bins(&request, 4096, 250), (16, 16));
    request.panel_width = Some(240);
    assert_eq!(contour_bins(&request, 4096, 10000), (12, 20));
    assert_eq!([1, 6, 100000].map(dokime_storage::default_bins), [5, 5, 30]);
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;
    use std::thread;

    use harmos_protocol::model::{Declarations, Section, StreamDeclaration};
    use prost::Message;
    use prost_types::{DescriptorProto, FieldDescriptorProto, FileDescriptorProto, FileDescriptorSet, field_descriptor_proto::Type};
    use tempfile::TempDir;

    use super::{
        Bounds, DEFAULT_POINTS, Digest, PlotColumn, PlotPayload, Sha256, Value, batch, order_categories, plot_analysis_result,
        snapshots_at, value,
    };
    use dokime_protocol::host::evidence::RecordsAppendRequest;
    use dokime_protocol::host::plots::NullableNumber;
    use dokime_protocol::host::plots::{PlotRequest, PlotWindow, SnapshotsListResponse};
    use dokime_protocol::model::{DataExpression, Downsample, EvidenceScope, FieldReference, Import, Origin, PlotKind, PluginRun, origin};
    use dokime_protocol::model::{
        FieldContract, FilterOperator, Metadata, PlotFilter, RecordContract, RecordContracts, StreamContract, StreamContracts,
    };
    use dokime_storage::{Evidence, Execution, Sample, StorageSettings, Store, storage_defaults};
    use std::time::Duration;

    /// Stored Chunks One Windowed Read May Decode Whatever the Run Age: Its Window Plus the Unmerged Tail.
    const DECODE_LIMIT: u64 = 32;

    fn cells(payload: &PlotPayload, index: usize) -> &[dokime_protocol::host::plots::PlotStatisticCell] {
        let table = payload.statistics.as_ref().unwrap();
        assert_eq!(table.rows.len(), payload.series.len());
        assert_eq!(table.rows[index].cells.len(), table.columns.len());
        &table.rows[index].cells
    }
    fn count(payload: &PlotPayload, index: usize) -> u64 {
        let Some(value::Kind::UnsignedInteger(n)) = cells(payload, index)[0].value.as_ref().unwrap().kind else { panic!() };
        n
    }
    fn counts(payload: &PlotPayload) -> Vec<(&str, u64)> {
        payload.series.iter().enumerate().map(|(i, s)| (s.key.as_str(), count(payload, i))).collect()
    }
    async fn readings(fields: &[(&str, Type, &str)]) -> ((TempDir, dokime_storage::Attached), Store) {
        streams(fields, &["readings"]).await
    }

    async fn streams(fields: &[(&str, Type, &str)], streams: &[&str]) -> ((TempDir, dokime_storage::Attached), Store) {
        let root = tempfile::tempdir().unwrap();
        // Save Previews With Every Chunk, So a Read's Work Depends Only on Its Window.
        let settings = StorageSettings {
            flush_interval: Duration::ZERO,
            ..storage_defaults()
        };
        let (store, attached) = Store::open_attached_with(root.path(), settings).await.unwrap();
        let field = fields
            .iter()
            .enumerate()
            .map(|(index, (name, kind, _))| FieldDescriptorProto {
                name: Some((*name).into()),
                number: Some(index as i32 + 1),
                r#type: Some(*kind as i32),
                ..Default::default()
            })
            .collect();
        let mut catalog = Declarations {
            types: Some(FileDescriptorSet {
                file: vec![FileDescriptorProto {
                    name: Some("plots.proto".into()),
                    package: Some("plots".into()),
                    syntax: Some("proto3".into()),
                    message_type: vec![DescriptorProto {
                        name: Some("Row".into()),
                        field,
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
            }),
            streams: streams
                .iter()
                .map(|stream| StreamDeclaration {
                    id: (*stream).into(),
                    row: "plots.Row".into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let contracts = StreamContracts {
            streams: streams
                .iter()
                .map(|stream| StreamContract {
                    identifier: (*stream).into(),
                    fields: fields
                        .iter()
                        .map(|(name, _, unit)| FieldContract {
                            identifier: (*name).into(),
                            unit: (*unit).into(),
                            ..Default::default()
                        })
                        .collect(),
                    ..Default::default()
                })
                .collect(),
        };
        catalog.sections.push(Section {
            r#type: "dokime.model.v1.StreamContracts".into(),
            payload: contracts.encode_to_vec(),
        });
        catalog.sections.push(Section {
            r#type: "dokime.model.v1.RecordContracts".into(),
            payload: RecordContracts {
                records: vec![RecordContract {
                    metadata: Some(Metadata {
                        identifier: "status".into(),
                        ..Default::default()
                    }),
                    message: "plots.Row".into(),
                    ..Default::default()
                }],
            }
            .encode_to_vec(),
        });
        store
            .create(&Execution {
                identifier: "execution".into(),
                cycle: "cycle".into(),
                origin: Some(Origin {
                    kind: Some(origin::Kind::Import(Import::default())),
                }),
                catalog: catalog.encode_to_vec(),
                ..Default::default()
            })
            .unwrap();
        for stream in streams {
            store.open_stream("execution", stream).unwrap();
        }
        ((root, attached), store)
    }

    /// Save Two 10 Hz Streams in One Block per Five Seconds Each; the Second Lags the First by 50 ms and Reads Ten Times
    /// Its Index.
    async fn paired_streams(seconds: i64) -> ((TempDir, dokime_storage::Attached), Store) {
        let (root, store) = streams(&[("value", Type::Double, "")], &["readings", "other"]).await;
        for chunk in (0..seconds * 10).collect::<Vec<i64>>().chunks(50) {
            for (stream, offset, scale) in [("readings", 0, 1.0), ("other", 50_000_000, 10.0)] {
                let samples = chunk
                    .iter()
                    .map(|index| Sample {
                        stream: stream.into(),
                        source_ns: index * 100_000_000 + offset,
                        sequence: *index as u64,
                        row: Tracking {
                            value: *index as f64 * scale,
                            ..Default::default()
                        }
                        .encode_to_vec(),
                        ..Default::default()
                    })
                    .collect::<Vec<_>>();
                store.append_samples("execution", &samples).await.unwrap();
                store.flush().await.unwrap();
            }
        }
        (root, store)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn batch_larger_than_worker_bound_preserves_every_envelope_in_request_order() {
        let (_root, store) = readings(&[("value", Type::Double, "")]).await;
        let samples = (0..6)
            .map(|index| Sample {
                stream: "readings".into(),
                source_ns: index,
                sequence: index as u64,
                ..Default::default()
            })
            .collect::<Vec<_>>();
        store.append_samples("execution", &samples).await.unwrap();
        store.flush().await.unwrap();
        let cut = store.cut("execution").unwrap();
        let (reader, _cancellation) = store.read_session().unwrap();
        let count = thread::available_parallelism().map_or(1, |threads| threads.get()) + 2;
        let requests = (0..count)
            .rev()
            .map(|index| PlotRequest {
                plot_id: Some(format!("plot-{index}")),
                scope: Some(EvidenceScope {
                    execution_id: Some("execution".into()),
                    ..Default::default()
                }),
                stream: "readings".into(),
                y_keys: vec!["value".into()],
                plot_type: PlotKind::TimeSeries as i32,
                technique: Downsample::Lttb as i32,
                max_points: Some((index + 4) as u64),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        let mut expected = Vec::new();
        for request in &requests {
            expected.extend(snapshots_at(&reader, &cut, vec![request.clone()], count + 4, 0, "epoch").await.unwrap());
        }
        let actual = snapshots_at(&reader, &cut, requests.clone(), count + 4, 0, "epoch").await.unwrap();
        assert_eq!(actual, expected);
        assert!(actual.iter().all(|envelope| envelope.payload.as_ref().unwrap().series[0].raw_points == samples.len() as u64));
        assert_eq!(
            actual.iter().map(|envelope| &envelope.plot_id).collect::<Vec<_>>(),
            requests.iter().map(|request| request.plot_id.as_ref().unwrap()).collect::<Vec<_>>()
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_plot_carries_the_start_of_its_run_and_not_of_its_plugin() {
        let (_root, store) = readings(&[("value", Type::Double, "")]).await;
        let imported = store.cut("execution").unwrap().execution;
        let run = PluginRun {
            test_case: Some(Default::default()),
            plugin: "bench".into(),
            template: "supply".into(),
            digest: Sha256::digest(&imported.catalog).to_vec(),
            started_at: Some(super::projection::timestamp(5_000_000_000)),
        };
        store
            .create(&Execution {
                identifier: "run".into(),
                origin: Some(Origin { kind: Some(origin::Kind::PluginRun(run)) }),
                ..imported
            })
            .unwrap();
        store.open_stream("run", "readings").unwrap();
        for execution in ["execution", "run"] {
            for receipt_ns in [60_000_000_000, 70_000_000_000] {
                let fact = Evidence {
                    kind: "step:start".into(),
                    step: "measure".into(),
                    receipt_ns,
                    ..Default::default()
                };
                store.append(execution, fact).await.unwrap();
            }
            let samples = (61..400).map(|second| Sample {
                stream: "readings".into(),
                source_ns: second * 1_000_000_000,
                sequence: second as u64,
                ..Default::default()
            });
            store.append_samples(execution, &samples.collect::<Vec<_>>()).await.unwrap();
        }
        store.flush().await.unwrap();
        let started = async |execution: &str| {
            let request = PlotRequest {
                scope: Some(EvidenceScope {
                    execution_id: Some(execution.into()),
                    ..Default::default()
                }),
                stream: "readings".into(),
                y_keys: vec!["value".into()],
                plot_type: PlotKind::TimeSeries as i32,
                window_s: Some(60.),
                ..Default::default()
            };
            let cut = store.cut(execution).unwrap();
            let mut page = snapshots_at(&store, &cut, vec![request], 1000, 0, "epoch").await.unwrap();
            let payload = page.remove(0).payload.unwrap();
            assert!(payload.frame.as_ref().unwrap().time[0] > 300.);
            payload.run_started_at
        };
        assert_eq!(started("run").await.as_deref(), Some("1970-01-01T00:01:00Z"));
        assert_eq!(started("execution").await, None);
    }

    #[derive(Clone, PartialEq, Message)]
    struct Waveform {
        #[prost(double, tag = "1")]
        value: f64,

        #[prost(double, tag = "2")]
        elapsed_s: f64,

        #[prost(bool, tag = "3")]
        phase: bool,
    }

    async fn waveform(period_ns: i64) -> ((TempDir, dokime_storage::Attached), Store, Vec<Sample>) {
        let (root, store) = readings(&[("value", Type::Double, ""), ("elapsed_s", Type::Double, "s"), ("phase", Type::Bool, "")]).await;
        let samples = (0..11801)
            .map(|index| Sample {
                stream: "readings".into(),
                source_ns: index * period_ns,
                row: Waveform {
                    value: (index as f64 * TAU / 20.0).sin(),
                    elapsed_s: index as f64 * period_ns as f64 / 1e9,
                    phase: index > 1000,
                }
                .encode_to_vec(),
                sequence: index as u64,
                ..Default::default()
            })
            .collect::<Vec<_>>();
        store.append_samples("execution", &samples).await.unwrap();
        store.flush().await.unwrap();
        (root, store, samples)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sealed_plots_are_generated_at_their_seal_so_rereads_match() {
        let (_root, store, _) = waveform(1_000_000_000).await;
        let mut cut = store.cut("execution").unwrap();
        // The Execution's Opening and the Stream Schema Precede the Samples.
        cut.frontier = 2 + 5;
        let (reader, _cancellation) = store.read_session().unwrap();
        let request = PlotRequest {
            scope: Some(EvidenceScope {
                execution_id: Some("execution".into()),
                ..Default::default()
            }),
            stream: "readings".into(),
            y_keys: vec!["elapsed_s".into()],
            plot_type: PlotKind::TimeSeries as i32,
            ..Default::default()
        };
        let generated = |envelopes: Vec<super::PlotEnvelope>| envelopes[0].payload.as_ref().unwrap().generated_at.clone();
        let open = snapshots_at(&reader, &cut, vec![request.clone()], 1000, 7_000_000_000, "epoch").await.unwrap();
        assert_eq!(generated(open), crate::host::projection::timestamp(7_000_000_000).to_string());
        cut.state = dokime_storage::ExecutionState::Sealed;
        cut.execution.sealed_at = Some(crate::host::projection::timestamp(3_000_000_000));
        let first = snapshots_at(&reader, &cut, vec![request.clone()], 1000, 7_000_000_000, "epoch").await.unwrap();
        let later = snapshots_at(&reader, &cut, vec![request], 1000, 9_000_000_000, "epoch").await.unwrap();
        assert_eq!(generated(first.clone()), crate::host::projection::timestamp(3_000_000_000).to_string());
        assert_eq!(first, later);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_steady_live_plot_too_large_to_send_keeps_the_requested_detail() {
        let (_root, store, _) = waveform(1_000_000).await;
        let request = PlotRequest {
            scope: Some(EvidenceScope {
                execution_id: Some("execution".into()),
                ..Default::default()
            }),
            stream: "readings".into(),
            y_keys: vec!["value".into()],
            plot_type: PlotKind::TimeSeries as i32,
            max_points: Some(1200),
            ..Default::default()
        };
        let draw = async |limit| super::snapshots(None, &store, vec![request.clone()], 1000, 0, "epoch", limit).await.unwrap().remove(0);
        let points = |envelope: &super::PlotEnvelope| envelope.diagnostics.as_ref().unwrap().point_count;

        // Steady Bins Exceed the Requested Points. A Reply They Overfill Returns to Those Points Instead of Half of Them.
        let steady = draw(None).await;
        assert!((1201..=4 * 376).contains(&points(&steady)));
        let limit = steady.encoded_len();
        let requested = draw(Some(limit)).await;
        assert!((900..=1200).contains(&points(&requested)));
        assert!(requested.encoded_len() < limit);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn default_window_reports_every_statistic_from_constructed_rows() {
        let (_root, store, _) = waveform(1_000_000_000).await;
        let mut cut = store.cut("execution").unwrap();
        // The Execution's Opening and the Stream Schema Precede the Samples.
        cut.frontier = 2 + 5;
        let (reader, _cancellation) = store.read_session().unwrap();
        let request = PlotRequest {
            scope: Some(EvidenceScope {
                execution_id: Some("execution".into()),
                ..Default::default()
            }),
            stream: "readings".into(),
            y_keys: vec!["elapsed_s".into()],
            plot_type: PlotKind::TimeSeries as i32,
            max_points: Some(4),
            ..Default::default()
        };
        for technique in [Downsample::Auto, Downsample::MinMax, Downsample::Lttb] {
            let request = PlotRequest {
                technique: technique as i32,
                ..request.clone()
            };
            let envelopes = snapshots_at(&reader, &cut, vec![request.clone()], 1000, 0, "epoch").await.unwrap();
            let payload = envelopes[0].payload.as_ref().unwrap();
            let summary = cells(payload, 0);
            assert_eq!(count(payload, 0), 5);
            for (cell, expected) in summary[1..].iter().zip([0., 4., 2., 2., 2.0_f64.sqrt(), 6.0_f64.sqrt()]) {
                let Some(value::Kind::Number(n)) = cell.value.as_ref().unwrap().kind else { panic!() };
                assert!((n - expected).abs() < 1e-12);
            }
            let explicit = PlotRequest {
                summary_window: Some(PlotWindow { from: 0.0, to: 4.0 }),
                ..request
            };
            let explicit = snapshots_at(&reader, &cut, vec![explicit], 1000, 0, "epoch").await.unwrap();
            assert_eq!(summary, cells(explicit[0].payload.as_ref().unwrap(), 0));
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn boolean_time_series_reduce_to_states_without_changing_numeric_reduction() {
        let (_root, store, samples) = waveform(60_000_000_000).await;
        let cut = store.cut("execution").unwrap();
        let (reader, _cancellation) = store.read_session().unwrap();
        let request = PlotRequest {
            scope: Some(EvidenceScope {
                execution_id: Some("execution".into()),
                ..Default::default()
            }),
            stream: "readings".into(),
            y_keys: vec!["phase".into(), "elapsed_s".into()],
            plot_type: PlotKind::TimeSeries as i32,
            max_points: Some(16),
            summary_window: Some(PlotWindow { from: 0.0, to: 708000.0 }),
            ..Default::default()
        };
        for technique in [Downsample::Auto, Downsample::MinMax, Downsample::Lttb] {
            let request = PlotRequest {
                technique: technique as i32,
                ..request.clone()
            };
            let envelopes = snapshots_at(&reader, &cut, vec![request.clone(), request], 1000, 0, "epoch").await.unwrap();
            assert_eq!(envelopes[0].payload, envelopes[1].payload);
            let payload = envelopes[0].payload.as_ref().unwrap();
            for field in ["phase", "elapsed_s"] {
                let index = payload.series.iter().position(|series| series.key == field).unwrap();
                let column = &payload.frame.as_ref().unwrap().series[index];
                assert!(column.y.len() <= 16);
                assert_eq!(payload.series[index].raw_points, samples.len() as u64);
                let summary = cells(payload, index);
                assert_eq!(count(payload, index), samples.len() as u64);
                if field == "phase" {
                    assert!(column.y.iter().all(|value| matches!(value.value, Some(0.0 | 1.0))));
                    assert_eq!(column.y.first().unwrap().value, Some(0.0));
                    assert_eq!(column.y.last().unwrap().value, Some(1.0));
                    assert!(summary[1..].iter().all(|c| c.value.is_none()));
                } else {
                    assert_eq!(column.y.first().unwrap().value, Some(0.0));
                    assert_eq!(column.y.last().unwrap().value, Some(708000.0));
                    assert_eq!(summary[3].value.as_ref().unwrap().kind, Some(value::Kind::Number(354000.0)));
                }
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn xy_display_budget_preserves_samples_and_uses_the_requested_point_count() {
        let (_root, store, samples) = waveform(1_000_000).await;
        let cut = store.cut("execution").unwrap();
        let (reader, _cancellation) = store.read_session().unwrap();
        for technique in [Downsample::Auto, Downsample::Raw, Downsample::MinMax, Downsample::Lttb] {
            for budget in [1, 2, 3, 2000, 11801, 20000] {
                let request = PlotRequest {
                    plot_id: Some("voltage".into()),
                    scope: Some(EvidenceScope {
                        execution_id: Some("execution".into()),
                        ..Default::default()
                    }),
                    stream: "readings".into(),
                    x_key: Some("elapsed_s".into()),
                    y_keys: vec!["value".into()],
                    plot_type: PlotKind::Xy as i32,
                    technique: technique as i32,
                    max_points: Some(budget),
                    ..Default::default()
                };
                let bounds = Bounds {
                    maximum: 1000,
                    now_ns: 0,
                    epoch: "epoch",
                    message_bytes: Some(4 * 1024 * 1024),
                };
                let envelopes = batch(None, &reader, vec![request.clone()], None, bounds).await.unwrap();
                let payload = envelopes[0].payload.as_ref().unwrap();
                let columns = &payload.frame.as_ref().unwrap().series;
                assert_eq!(columns[0].y.len(), budget.min(samples.len() as u64) as usize);
                assert_eq!(envelopes[0].diagnostics.as_ref().unwrap().raw_point_count, samples.len() as u64);
                if budget >= samples.len() as u64 {
                    assert!(payload.series.iter().all(|series| !series.downsampled));
                    for (index, (x, y)) in columns[0].x.iter().zip(&columns[0].y).enumerate() {
                        assert_eq!(x.kind, Some(value::Kind::Number(index as f64 / 1000.0)));
                        assert_eq!(y.value, Some((index as f64 * TAU / 20.0).sin()));
                    }
                }
                if budget == 2000 && technique == Downsample::Auto {
                    let summaries = counts(payload);
                    assert_eq!(summaries, vec![("value", samples.len() as u64)]);
                    let columns = &payload.statistics.as_ref().unwrap().columns;
                    assert_eq!(columns[1].unit, "s");
                    assert!(columns[2].unit.is_empty());
                    // The saved pyramid and the reduced live frame share the full path's measurements.
                    let detailed = PlotRequest {
                        max_points: Some(samples.len() as u64),
                        ..request.clone()
                    };
                    let mut saved = snapshots_at(&reader, &cut, vec![detailed], 1000, 0, "epoch").await.unwrap();
                    dokime_protocol::zoom::index(std::slice::from_ref(&request), &mut saved);
                    let saved = saved[0].payload.as_ref().unwrap();
                    assert!(dokime_protocol::zoom::Pyramid::read(saved.context.as_ref()).is_some());
                    assert_eq!(saved.statistics, payload.statistics);
                    let colored = PlotRequest {
                        y_keys: Vec::new(),
                        y_expressions: vec![FieldReference::new("readings").field("value")],
                        color_expressions: vec![FieldReference::new("readings").field("elapsed_s")],
                        ..request.clone()
                    };
                    let colored = snapshots_at(&reader, &cut, vec![colored], 1000, 0, "epoch").await.unwrap();
                    let column = &colored[0].payload.as_ref().unwrap().frame.as_ref().unwrap().series[0];
                    assert_eq!(column.color.len(), column.y.len());
                    let uncolored = PlotRequest {
                        y_keys: Vec::new(),
                        y_expressions: vec![FieldReference::new("readings").field("value")],
                        color_expressions: vec![DataExpression::default()],
                        ..request.clone()
                    };
                    let uncolored = snapshots_at(&reader, &cut, vec![uncolored], 1000, 0, "epoch").await.unwrap();
                    assert!(uncolored[0].payload.as_ref().unwrap().frame.as_ref().unwrap().series[0].color.is_empty());
                    let grouped = PlotRequest {
                        series_by: Some("phase".into()),
                        ..request.clone()
                    };
                    let grouped = snapshots_at(&reader, &cut, vec![grouped], 1000, 0, "epoch").await.unwrap();
                    let payload = grouped[0].payload.as_ref().unwrap();
                    assert_eq!(payload.frame.as_ref().unwrap().point_count, budget);
                    assert_eq!(payload.series.len(), 2);
                    assert!(payload.series.iter().all(|series| series.downsampled));
                    let keys = payload.series.iter().map(|series| (series.key.as_str(), series.raw_points)).collect::<Vec<_>>();
                    let summaries = counts(payload);
                    assert_eq!(summaries, keys);
                }
                let response = SnapshotsListResponse { envelopes, ..Default::default() };
                if budget >= samples.len() as u64 {
                    let temporal = PlotRequest {
                        plot_type: PlotKind::TimeSeries as i32,
                        panel_width: Some(1),
                        ..request.clone()
                    };
                    let temporal = snapshots_at(&reader, &cut, vec![temporal], 1000, 0, "epoch").await.unwrap();
                    let payload = temporal[0].payload.as_ref().unwrap();
                    assert_eq!(payload.frame.as_ref().unwrap().series[0].y.len(), samples.len());
                    assert_eq!(payload.bucket_width_s, None);
                    assert_eq!(temporal[0].diagnostics.as_ref().unwrap().resolution_nanos, 0);
                    let grouped = PlotRequest {
                        plot_type: PlotKind::TimeSeries as i32,
                        series_by: Some("phase".into()),
                        ..request.clone()
                    };
                    let grouped = snapshots_at(&reader, &cut, vec![grouped], 1000, 0, "epoch").await.unwrap();
                    let frame = grouped[0].payload.as_ref().unwrap().frame.as_ref().unwrap();
                    assert_eq!(frame.point_count, samples.len() as u64);
                    assert_eq!(frame.series.len(), 2);
                }
                eprintln!(
                    "XY {technique:?}: {budget} Budget, {} Points, {} Encoded Bytes",
                    response.envelopes[0].diagnostics.as_ref().unwrap().point_count,
                    response.encoded_len()
                );
                if budget == 2000 && technique == Downsample::Auto {
                    let bounds = Bounds {
                        maximum: 1000,
                        now_ns: 0,
                        epoch: "epoch",
                        message_bytes: Some(response.encoded_len()),
                    };
                    let exact = batch(None, &reader, vec![request], None, bounds).await.unwrap();
                    assert_eq!(exact, response.envelopes);
                }
            }
        }
    }

    #[derive(Clone, PartialEq, Message)]
    struct Tracking {
        #[prost(double, tag = "1")]
        value: f64,

        #[prost(double, tag = "2")]
        lost: f64,

        #[prost(uint64, tag = "3")]
        cell: u64,
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn tables_follow_the_samples_through_live_frozen_and_embedded_reports() {
        use PlotKind::*;
        use dokime_protocol::{
            host::{ReportCapture, ReportExecution},
            model::{GridChart as Grid, PlotFftOptions, Reduction},
        };
        let (_root, store) = readings(&[("x_m", Type::Double, "m"), ("y_m", Type::Double, "m"), ("level_v", Type::Uint64, "V")]).await;
        let rows = [1, 2, 2, 2, 3, 4, 5, 6, 20]
            .into_iter()
            .enumerate()
            .map(|(i, cell)| Sample {
                stream: "readings".into(),
                source_ns: 1,
                sequence: i as u64,
                row: Tracking {
                    value: i as f64 * 3.,
                    lost: i as f64 * 4.,
                    cell,
                }
                .encode_to_vec(),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        store.append_samples("execution", &rows).await.unwrap();
        store.flush().await.unwrap();
        let cut = store.cut("execution").unwrap();
        let field = |name: &str| Some(FieldReference::new("readings").field(name));
        let request = |kind: PlotKind| PlotRequest {
            plot_id: Some(kind.as_str_name().into()),
            scope: Some(EvidenceScope {
                execution_id: Some("execution".into()),
                ..Default::default()
            }),
            stream: "readings".into(),
            plot_type: kind as i32,
            y_keys: vec!["level_v".into()],
            ..Default::default()
        };
        let requests = vec![
            PlotRequest {
                y_keys: vec!["level_v".into(), "y_m".into()],
                unit: Some("V".into()),
                ..request(TimeSeries)
            },
            PlotRequest {
                max_points: Some(4),
                ..request(Histogram)
            },
            PlotRequest {
                x_key: Some("x_m".into()),
                y_keys: vec!["y_m".into()],
                max_points: Some(2),
                ..request(Xy)
            },
            PlotRequest {
                x_key: Some("x_m".into()),
                y_keys: vec!["y_m".into()],
                max_points: Some(4),
                ..request(Trajectory)
            },
            PlotRequest { x_key: Some("x_m".into()), ..request(Xy) },
            PlotRequest {
                x_key: Some("x_m".into()),
                ..request(Bar)
            },
            PlotRequest {
                x_key: Some("x_m".into()),
                ..request(Pie)
            },
            PlotRequest {
                cell_expression: field("x_m"),
                ..request(HeatStrip)
            },
            PlotRequest {
                grid: Some(Grid {
                    row: field("x_m"),
                    column: field("y_m"),
                    ..Default::default()
                }),
                reduction: Some(Reduction::Mean as i32),
                ..request(GridChart)
            },
            request(BoxPlot),
            PlotRequest {
                fft: Some(PlotFftOptions {
                    sample_rate_hz: Some(9.),
                    ..Default::default()
                }),
                ..request(FrequencySeries)
            },
            PlotRequest {
                x_key: Some("x_m".into()),
                y_keys: vec!["y_m".into()],
                z_field: Some("level_v".into()),
                max_points: Some(9),
                ..request(Contour)
            },
        ];
        let mut requests = requests;
        requests.push(PlotRequest {
            max_points: Some(400),
            ..requests[11].clone()
        });
        requests.push(PlotRequest {
            xy_interval: Some(super::XyInterval::Sigma as i32),
            max_points: Some(100),
            ..requests[2].clone()
        });
        let v = || field("level_v").unwrap();
        requests.push(PlotRequest {
            y_expressions: vec![v().min(), v().percentile(95.), v().count()],
            arrangement: Some(dokime_protocol::model::BarArrangement::Grouped as i32),
            y_keys: vec![],
            ..requests[5].clone()
        });
        let live = super::snapshots(None, &store, requests.clone(), 1000, 0, "epoch", None).await.unwrap();
        let (reader, _cancel) = store.read_session().unwrap();
        let frozen = snapshots_at(&reader, &cut, requests, 4, 0, "epoch").await.unwrap();
        assert_eq!(live, frozen);
        let capture = ReportCapture {
            executions: vec![ReportExecution {
                plots: Some(SnapshotsListResponse { envelopes: frozen, ..Default::default() }),
                ..Default::default()
            }],
            ..Default::default()
        };
        let report = crate::host::reports::round_trip(&capture);
        assert_eq!(live, report.executions[0].plots.as_ref().unwrap().envelopes);
        let data = |i: usize| live[i].payload.as_ref().unwrap();
        let table = |i| data(i).statistics.as_ref().unwrap();
        let check = |i, expected: &[f64]| {
            let row = cells(data(i), 0);
            assert_eq!(row.len(), expected.len());
            for (c, &v) in row.iter().zip(expected) {
                let actual = match c.value.as_ref().and_then(|v| v.kind.as_ref()).unwrap() {
                    value::Kind::Number(v) => *v,
                    value::Kind::UnsignedInteger(v) => *v as f64,
                    other => panic!("{other:?}"),
                };
                assert!((actual - v).abs() < 1e-9, "plot {i}: {actual} vs {v}");
            }
        };
        assert_eq!(table(0).columns[1].unit, "V");
        assert_eq!(cells(data(0), 1)[1].unit.as_deref(), Some("m"));
        assert!(table(0).columns[0].unit.is_empty());
        let h = cells(data(1), 0);
        assert_eq!(count(data(1), 0), 9);
        assert_eq!(h[1].value.as_ref().unwrap().kind, Some(value::Kind::UnsignedInteger(5)));
        assert!(matches!(h[2].value.as_ref().unwrap().kind,Some(value::Kind::Number(v)) if (v-(274_f64/9.).sqrt()).abs()<1e-9));
        assert!(matches!(h[3].value.as_ref().unwrap().kind,Some(value::Kind::Number(v)) if (v-2.).abs()<0.01));
        for i in [2, 3] {
            check(i, &[9., 24., 32., 40.]);
        }
        assert!(cells(data(4), 0)[3].value.is_none());
        assert_eq!(table(4).columns[2].unit, "V");
        let bars = cells(data(5), 0);
        for (j, n) in [9, 45, 20].into_iter().enumerate() {
            assert_eq!(bars[j].value.as_ref().unwrap().kind, Some(value::Kind::UnsignedInteger(n)));
        }
        assert_eq!(bars[3].value.as_ref().unwrap().kind, Some(value::Kind::Text("24".into())));
        assert!(data(6).statistics.is_none());
        for i in [7, 8] {
            check(i, &[1., 20., 5., 9.]);
        }
        assert_eq!(
            table(10).columns.iter().map(|c| c.unit.as_str()).collect::<Vec<_>>(),
            ["Hz", "V", "%", "%", "%", "%", "%", "Hz", "dB", "V", "V"]
        );
        check(11, &[1.5, 13., 4.8, 5.]);
        assert_eq!(table(11), table(12));
        assert_eq!(table(2), table(13));
        assert_eq!(table(14).rows.len(), 3);
        assert_eq!(table(14).columns[1].unit, "V");
        assert_eq!(cells(data(14), 0)[1].value, bars[1].value);
        assert_eq!(cells(data(14), 2)[1].unit.as_deref(), Some(""));
        assert_eq!(cells(data(14), 2)[1].value, bars[0].value);

        store.close_streams("execution").unwrap();
        store.close("execution", dokime_protocol::model::Termination::Completed, Default::default()).await.unwrap();
        store.seal("execution", Default::default()).unwrap();
        let sealed = store.cut("execution").unwrap();
        let boxes = snapshots_at(&reader, &sealed, vec![request(BoxPlot)], 1000, 0, "epoch").await.unwrap();
        let row = cells(boxes[0].payload.as_ref().unwrap(), 0);
        for (c, n) in row.iter().zip([9., 3., 2., 5., 3., 1.]) {
            assert!(match c.value.as_ref().unwrap().kind {
                Some(value::Kind::Number(v)) => v == n,
                Some(value::Kind::UnsignedInteger(v)) => v as f64 == n,
                _ => false,
            });
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn nonfinite_samples_are_skipped_like_missing_values_by_every_plot() {
        // Declare a Tracked Distance, an Always-Lost Distance and a Status Record
        let (_root, store) = readings(&[("value", Type::Double, ""), ("lost", Type::Double, ""), ("cell", Type::Uint64, "")]).await;

        // Lose the Target Between Finite Readings and Sample It at Status Events
        let values = [1.0, f64::NAN, 2.0, f64::INFINITY, 3.0, f64::NEG_INFINITY, 4.0, 5.0];
        for (index, value) in values.into_iter().enumerate() {
            let source_ns = index as i64 * 1_000_000_000;
            let row = Tracking {
                value,
                lost: [f64::NAN, f64::INFINITY, f64::NEG_INFINITY][index % 3],
                cell: index as u64 % 2 + 1,
            };
            let sample = Sample {
                stream: "readings".into(),
                source_ns,
                sequence: index as u64,
                row: row.encode_to_vec(),
                ..Default::default()
            };
            store.append_samples("execution", &[sample]).await.unwrap();
            if [1, 2, 3, 6].contains(&index) {
                let status = Evidence {
                    kind: "record:status".into(),
                    source_ns: source_ns + 500_000_000,
                    payload: RecordsAppendRequest::default().encode_to_vec(),
                    ..Default::default()
                };
                store.append("execution", status).await.unwrap();
            }
        }
        store.flush().await.unwrap();

        // Request Every Plot Reading the Distances
        let cut = store.cut("execution").unwrap();
        let (reader, _cancellation) = store.read_session().unwrap();
        let request = |kind: PlotKind, field: &str| PlotRequest {
            scope: Some(EvidenceScope {
                execution_id: Some("execution".into()),
                ..Default::default()
            }),
            stream: "readings".into(),
            y_keys: vec![field.into()],
            plot_type: kind as i32,
            ..Default::default()
        };
        let distance = FieldReference::new("readings").field("value").at("status", None);
        let sampled = PlotRequest {
            stream: String::new(),
            y_keys: Vec::new(),
            x_expression: Some(distance.clone()),
            filters: vec![PlotFilter {
                expression: Some(distance),
                operator: FilterOperator::Gt as i32,
                value: Some(Value { kind: Some(value::Kind::Number(0.0)) }),
            }],
            ..request(PlotKind::Histogram, "value")
        };
        let heat_strip = PlotRequest {
            cell_expression: Some(FieldReference::new("readings").field("cell")),
            ..request(PlotKind::HeatStrip, "value")
        };
        let mut payloads = Vec::new();
        for request in [
            request(PlotKind::TimeSeries, "value"),
            request(PlotKind::TimeSeries, "lost"),
            request(PlotKind::Histogram, "value"),
            request(PlotKind::Histogram, "lost"),
            sampled,
            heat_strip,
            PlotRequest {
                x_key: Some("cell".into()),
                ..request(PlotKind::Xy, "value")
            },
            PlotRequest {
                series_by: Some("value".into()),
                ..request(PlotKind::TimeSeries, "value")
            },
            PlotRequest {
                max_points: Some(4),
                ..request(PlotKind::TimeSeries, "value")
            },
        ] {
            payloads.push(snapshots_at(&reader, &cut, vec![request], 1000, 0, "epoch").await.unwrap().remove(0).payload.unwrap());
        }
        let [series, lost, histogram, lost_histogram, sampled, heat_strip, xy, grouped, bucketed] = payloads.try_into().unwrap();
        assert_eq!(count(&xy, 0), 5);
        assert!(xy.statistics.as_ref().unwrap().columns.iter().all(|column| column.unit.is_empty()));

        // Check Time Series Serve and Summarize Only Finite Samples
        let number = |value: f64| Some(Value { kind: Some(value::Kind::Number(value)) });
        let summary = cells(&series, 0);
        // An Open Execution's Full-History Median Waits for Its Seal.
        assert_eq!((count(&series, 0), &summary[1].value, &summary[2].value, &summary[4].value), (5, &number(1.0), &number(5.0), &None));
        let ys = |payload: &PlotPayload| {
            payload.frame.as_ref().unwrap().series.iter().flat_map(|column| &column.y).map(|y| y.value).collect::<Vec<_>>()
        };
        assert_eq!(ys(&series), [Some(1.0), Some(2.0), Some(3.0), Some(4.0), Some(5.0)]);
        assert_eq!((count(&bucketed, 0), bucketed.bucket_width_s.is_some(), ys(&bucketed)), (5, true, vec![Some(1.0), Some(5.0)]));
        assert_eq!((count(&lost, 0), &cells(&lost, 0)[1].value), (0, &None));
        assert!(ys(&lost).is_empty());
        assert_eq!((grouped.series.len(), ys(&grouped)), (5, ys(&series)));
        // An Open Execution's Percentile Tile Is Estimated From the Field Histogram, Within One Fine Bin of the Exact Rank.
        let percentile = store.document_value(&cut, &FieldReference::new("readings").field("value").percentile(75.0)).unwrap();
        let Some(value::Kind::Number(percentile)) = percentile.kind else { panic!("expected a number") };
        assert!((4.0..4.01).contains(&percentile), "{percentile}");

        // Check Histograms of Streams and of Status Events Bin Only Finite Samples
        for (payload, n) in [(&histogram, 5), (&sampled, 4), (&lost_histogram, 0)] {
            assert_eq!(count(payload, 0), n);
            let Some(plot_analysis_result::Kind::Histogram(analysis)) = payload.analysis.clone().and_then(|analysis| analysis.result?.kind)
            else {
                panic!("expected a histogram");
            };
            assert_eq!(analysis.series[0].count, n);
            assert_eq!(analysis.series[0].bins.iter().map(|bin| bin.count).sum::<u64>(), n);
        }

        // Check Heat Strip Cells Show No Value for Nonfinite Samples
        assert_eq!(ys(&heat_strip), [Some(1.0), Some(2.0), Some(3.0), Some(4.0), None, None, None, Some(5.0)]);

        // Lose the Target for One Second in Every Ten of Two Minutes Sampled at 1 kHz
        let (_dense_root, dense) = readings(&[("value", Type::Double, "")]).await;
        let value = |index: i64| match index % 10_000 {
            0..1000 => f64::NAN,
            5000 => f64::INFINITY,
            _ => (index as f64 / 100.0).sin(),
        };
        for chunk in (0..120_000).collect::<Vec<i64>>().chunks(10_000) {
            let samples = chunk
                .iter()
                .map(|index| Sample {
                    stream: "readings".into(),
                    source_ns: index * 1_000_000,
                    sequence: *index as u64,
                    row: Tracking {
                        value: value(*index),
                        ..Default::default()
                    }
                    .encode_to_vec(),
                    ..Default::default()
                })
                .collect::<Vec<_>>();
            dense.append_samples("execution", &samples).await.unwrap();
        }
        dense.flush().await.unwrap();

        // Check Every Downsampling Technique Renders Only the Finite Samples
        let finite = (0..120_000).filter(|index| value(*index).is_finite()).count() as u64;
        let (cut, (reader, _cancellation)) = (dense.cut("execution").unwrap(), dense.read_session().unwrap());
        for technique in [Downsample::Auto, Downsample::MinMax, Downsample::Lttb] {
            let request = PlotRequest {
                technique: technique as i32,
                ..request(PlotKind::TimeSeries, "value")
            };
            let payload = snapshots_at(&reader, &cut, vec![request], 1000, 0, "epoch").await.unwrap().remove(0).payload.unwrap();
            let points = ys(&payload);
            assert_eq!((count(&payload, 0), payload.series[0].raw_points, payload.series[0].downsampled), (finite, finite, true));
            assert!((2..=DEFAULT_POINTS as usize).contains(&points.len()) && points.iter().all(|y| y.is_some_and(f64::is_finite)));
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn record_sampled_plots_read_blocks_per_record_whatever_the_stream_length() {
        let mut work = Vec::new();
        for seconds in [60, 600] {
            // Save a 10 Hz Stream in One Block per Five Seconds, With Three Status Records Early in the Run.
            let (root, store) = readings(&[("value", Type::Double, "")]).await;
            for chunk in (0..seconds * 10).collect::<Vec<i64>>().chunks(50) {
                let samples = chunk
                    .iter()
                    .map(|index| Sample {
                        stream: "readings".into(),
                        source_ns: index * 100_000_000,
                        sequence: *index as u64,
                        row: Tracking {
                            value: *index as f64,
                            ..Default::default()
                        }
                        .encode_to_vec(),
                        ..Default::default()
                    })
                    .collect::<Vec<_>>();
                store.append_samples("execution", &samples).await.unwrap();
                store.flush().await.unwrap();
            }
            for at_s in [12, 31, 47] {
                let status = Evidence {
                    kind: "record:status".into(),
                    source_ns: at_s * 1_000_000_000 + 50_000_000,
                    payload: RecordsAppendRequest::default().encode_to_vec(),
                    ..Default::default()
                };
                store.append("execution", status).await.unwrap();
            }

            // A Histogram of the Stream at Each Record Sees Exactly the Samples Preceding Them.
            let cut = store.cut("execution").unwrap();
            let before = root.1.work().await.unwrap().decoded_chunks;
            let (reader, _cancellation) = store.read_session().unwrap();
            let request = PlotRequest {
                scope: Some(EvidenceScope {
                    execution_id: Some("execution".into()),
                    ..Default::default()
                }),
                plot_type: PlotKind::Histogram as i32,
                x_expression: Some(FieldReference::new("readings").field("value").at("status", None)),
                ..Default::default()
            };
            let payload = snapshots_at(&reader, &cut, vec![request], 1000, 0, "epoch").await.unwrap().remove(0).payload.unwrap();
            let Some(plot_analysis_result::Kind::Histogram(analysis)) = payload.analysis.and_then(|analysis| analysis.result?.kind) else {
                panic!("expected a histogram");
            };
            let h = &analysis.series[0];
            assert_eq!((h.count, h.bins.first().unwrap().lower, h.bins.last().unwrap().upper), (3, 120.0, 470.0));
            work.push(root.1.work().await.unwrap().decoded_chunks - before);
        }

        // Ten Times the History Decodes No More Stored Chunks: Merged Small Chunks Bound Them Whatever the Run Age.
        assert!(work.iter().all(|work| *work <= DECODE_LIMIT), "{work:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn windowed_time_series_read_the_same_blocks_whatever_the_run_age() {
        let mut work = Vec::new();
        for seconds in [60, 600] {
            // Save a 10 Hz Stream in One Block per Five Seconds.
            let (root, store) = readings(&[("value", Type::Double, "")]).await;
            for chunk in (0..seconds * 10).collect::<Vec<i64>>().chunks(50) {
                let samples = chunk
                    .iter()
                    .map(|index| Sample {
                        stream: "readings".into(),
                        source_ns: index * 100_000_000,
                        sequence: *index as u64,
                        row: Tracking {
                            value: *index as f64,
                            ..Default::default()
                        }
                        .encode_to_vec(),
                        ..Default::default()
                    })
                    .collect::<Vec<_>>();
                store.append_samples("execution", &samples).await.unwrap();
                store.flush().await.unwrap();
            }

            // A Live Plot of the Last Thirty Seconds Draws Exactly Their Samples.
            let cut = store.cut("execution").unwrap();
            let before = root.1.work().await.unwrap().decoded_chunks;
            let (reader, _cancellation) = store.read_session().unwrap();
            let request = PlotRequest {
                scope: Some(EvidenceScope {
                    execution_id: Some("execution".into()),
                    ..Default::default()
                }),
                stream: "readings".into(),
                y_keys: vec!["value".into()],
                plot_type: PlotKind::TimeSeries as i32,
                window_s: Some(30.0),
                ..Default::default()
            };
            let payload = snapshots_at(&reader, &cut, vec![request], 1000, 0, "epoch").await.unwrap().remove(0).payload.unwrap();
            assert_eq!(payload.series[0].raw_points, 301);
            work.push(root.1.work().await.unwrap().decoded_chunks - before);
        }

        // Ten Times the History Decodes Only the Stored Chunks the Window Overlaps.
        assert!(work.iter().all(|work| *work <= DECODE_LIMIT), "{work:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn multi_stream_time_series_read_each_stream_window_whatever_the_run_age() {
        let mut work = Vec::new();
        for seconds in [60, 600] {
            let (root, store) = paired_streams(seconds).await;

            // A Live Plot of Both Streams Over the Last Thirty Seconds Draws Each Stream's Own Samples.
            let cut = store.cut("execution").unwrap();
            let before = root.1.work().await.unwrap().decoded_chunks;
            let (reader, _cancellation) = store.read_session().unwrap();
            let request = PlotRequest {
                scope: Some(EvidenceScope {
                    execution_id: Some("execution".into()),
                    ..Default::default()
                }),
                plot_type: PlotKind::TimeSeries as i32,
                y_expressions: vec![FieldReference::new("readings").field("value"), FieldReference::new("other").field("value")],
                window_s: Some(30.0),
                ..Default::default()
            };
            let payload = snapshots_at(&reader, &cut, vec![request], 1000, 0, "epoch").await.unwrap().remove(0).payload.unwrap();
            let labels = payload.series.iter().map(|series| (series.key.as_str(), series.raw_points)).collect::<Vec<_>>();
            assert_eq!(labels, [("other value", 301), ("value", 300)]);
            let frame = payload.frame.unwrap();
            let last = |column: &PlotColumn| match column.x.last().and_then(|value| value.kind.clone()) {
                Some(value::Kind::Number(time)) => (time, column.y.last().unwrap().value.unwrap()),
                _ => panic!("expected a numeric time"),
            };
            let end = (seconds * 10 - 1) as f64;
            let (other, readings) = (last(&frame.series[0]), last(&frame.series[1]));
            assert!((other.0 - (end / 10.0 + 0.05)).abs() < 1e-6 && other.1 == end * 10.0, "{other:?}");
            assert!((readings.0 - end / 10.0).abs() < 1e-6 && readings.1 == end, "{readings:?}");
            work.push(root.1.work().await.unwrap().decoded_chunks - before);
        }

        // Ten Times the History Decodes Only the Stored Chunks Each Window Overlaps.
        assert!(work.iter().all(|work| *work <= DECODE_LIMIT), "{work:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cross_stream_xy_joins_only_the_window_whatever_the_run_age() {
        let mut work = Vec::new();
        for seconds in [60, 600] {
            let (root, store) = paired_streams(seconds).await;

            // Each Sample of the Window Pairs With the Other Stream's Last Sample at or Before It, Even the First.
            let cut = store.cut("execution").unwrap();
            let before = root.1.work().await.unwrap().decoded_chunks;
            let (reader, _cancellation) = store.read_session().unwrap();
            let request = PlotRequest {
                scope: Some(EvidenceScope {
                    execution_id: Some("execution".into()),
                    ..Default::default()
                }),
                stream: "readings".into(),
                plot_type: PlotKind::Xy as i32,
                x_key: Some("value".into()),
                y_expressions: vec![FieldReference::new("other").field("value")],
                technique: Downsample::Raw as i32,
                window_s: Some(30.0),
                ..Default::default()
            };
            let payload = snapshots_at(&reader, &cut, vec![request], 1000, 0, "epoch").await.unwrap().remove(0).payload.unwrap();
            let column = &payload.frame.unwrap().series[0];
            let pairs = column
                .x
                .iter()
                .zip(&column.y)
                .map(|(x, y)| match x.kind {
                    Some(value::Kind::Number(x)) => (x, y.value.unwrap()),
                    _ => panic!("expected a numeric x"),
                })
                .collect::<Vec<_>>();
            assert_eq!(pairs.len(), 301);
            assert!(pairs.iter().all(|(x, y)| *y == (x - 1.0) * 10.0), "{:?}", &pairs[..3]);
            work.push(root.1.work().await.unwrap().decoded_chunks - before);
        }

        // Ten Times the History Reads No More Blocks: the Join Never Walks the Other Stream's Earlier History.
        assert!(work.iter().all(|work| *work <= DECODE_LIMIT), "{work:?}");
    }

    #[test]
    fn pareto_orders_exact_totals_above_float_precision_with_their_categories() {
        let mut column = PlotColumn {
            x: vec![
                Value {
                    kind: Some(value::Kind::Text("small".into())),
                },
                Value {
                    kind: Some(value::Kind::Text("large".into())),
                },
            ],
            y: vec![NullableNumber { value: Some(9_007_199_254_740_992.0) }; 2],
            totals: vec![
                Value {
                    kind: Some(value::Kind::UnsignedInteger(9_007_199_254_740_992)),
                },
                Value {
                    kind: Some(value::Kind::UnsignedInteger(9_007_199_254_740_993)),
                },
            ],
            ..Default::default()
        };
        let expected = column.x[1].clone();
        order_categories(&mut column).unwrap();
        assert_eq!(column.x[0], expected);
        assert_eq!(column.totals[0].kind, Some(value::Kind::UnsignedInteger(9_007_199_254_740_993)));
    }

    #[test]
    fn pareto_refuses_misaligned_or_nonfinite_totals_before_reordering() {
        let mut column = PlotColumn {
            x: vec![Value::default()],
            y: vec![NullableNumber { value: Some(1.0) }],
            ..Default::default()
        };
        let before = column.clone();
        assert!(order_categories(&mut column).is_err());
        assert_eq!(column, before);
        column.totals = vec![Value {
            kind: Some(value::Kind::Number(f64::INFINITY)),
        }];
        assert!(order_categories(&mut column).is_err());
        assert_eq!(column.x, before.x);
        assert_eq!(column.y, before.y);
    }
}

crate::native::unary!(SnapshotsListRequest, SnapshotsListResponse, context, "dokime.host.v1.plots", "Snapshots", "List");
