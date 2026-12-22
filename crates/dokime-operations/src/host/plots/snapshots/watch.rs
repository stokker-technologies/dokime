/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Plots Snapshots Watch

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;
use std::time::Duration;

// Third Party Imports
use harmos_protocol::model::Failure;
use tokio::sync::{mpsc, watch};
use tokio::time;
use tokio_stream::wrappers::ReceiverStream;

// Local Imports
use super::{list, overlay};
use crate::{
    Result,
    host::{self, Context, Output, evidence::selection},
};
use dokime_protocol::host::plots::PlotRequest;
use dokime_protocol::host::plots::PlotStreamKind;
use dokime_protocol::host::plots::PlotStreamUpdate;
use dokime_protocol::host::plots::SnapshotsListRequest;
use dokime_protocol::host::plots::SnapshotsWatchRequest;
use dokime_protocol::host::plots::SnapshotsWatchResponse;
use dokime_protocol::model::ExpressionSource;
use dokime_storage::{CycleRow, ExecutionState};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.plots.Snapshots/Watch";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Live Page Pacing: a Refresh Starts Once the Interval Since the Previous Page Started Has Passed, So Pages Keep a
/// Steady Cadence; a Page Slower Than the Interval Is Followed at Once, Without a Backlog. An Evaluation That Finds No
/// Plot Behind Starts the Interval Again.
struct Pacer {
    interval: Duration,
    started: time::Instant,
}

/// One Watched Plot and the Sources It Reads, Keyed as Storage Publishes Them: Streams by Identifier, Records by
/// Their Evidence Kind.
struct Plot {
    request: PlotRequest,
    sources: BTreeSet<String>,
    members: Vec<(String, u64)>,
}

/// One Falling-Behind Episode of a Watch: Logged When Refreshes Start Outlasting Their Interval and When They Keep Up Again.
#[derive(Default)]
struct Lag {
    episode: Option<Episode>,
}

struct Episode {
    since: time::Instant,
    refreshes: u64,
    slowest: Duration,
}

/* === Enums === */

#[derive(Debug, PartialEq, Eq)]
enum WatchProgress {
    /// The Plots, by Request Index, Whose Own Sources Published Past Their Last Frame.
    Refresh(Vec<usize>),

    Waiting,
    Complete,
}

/* === Traits === */

/* === Implementations === */

impl Pacer {
    fn start(interval: Duration) -> Self {
        Self { interval, started: time::Instant::now() }
    }

    fn due(&self) -> bool {
        time::Instant::now() >= self.started + self.interval
    }

    async fn wait(&self) {
        time::sleep_until(self.started + self.interval).await;
    }
}

impl Plot {
    fn new(request: PlotRequest) -> Self {
        let mut sources = request
            .sources()
            .into_iter()
            .map(|source| match source {
                ExpressionSource::Stream(stream) => stream.to_owned(),
                ExpressionSource::Record(record) => format!("record:{record}"),
            })
            .collect::<BTreeSet<_>>();
        // A Step's Boundaries Bound the Rows a Step-Scoped Plot Reads.
        if request.scope.as_ref().and_then(|scope| scope.step_id.as_deref()).is_some_and(|step| !step.is_empty()) {
            sources.extend(["step:start".to_owned(), "step:end".to_owned()]);
        }
        Self { request, sources, members: Vec::new() }
    }

    fn cycle(&self) -> Option<&str> {
        let scope = self.request.scope.as_ref()?;
        (self.request.at.is_none() && scope.execution_id.is_none()).then_some(scope.cycle_id.as_deref()?)
    }

    fn runs<'a>(&'a self, rows: &'a [CycleRow]) -> impl Iterator<Item = &'a CycleRow> {
        overlay::members(rows, self.request.scope.as_ref().unwrap(), self.request.at.as_ref()).map(|(_, row)| row)
    }

    /// The Last Position Any Source of This Plot Published, Including Records Its Markers Match; a Plot Naming No
    /// Source Follows Every Source.
    fn latest(&self, published: &BTreeMap<String, u64>) -> u64 {
        if self.sources.is_empty() {
            return published.values().copied().max().unwrap_or(0);
        }
        let marked = published
            .range::<str, _>((Bound::Included("record:"), Bound::Unbounded))
            .map_while(|(kind, position)| Some((kind.strip_prefix("record:")?, position)))
            .filter(|(record, _)| self.request.marker_record_types.iter().any(|pattern| selection::matches(pattern, record)));
        self.sources
            .iter()
            .filter_map(|source| published.get(source))
            .chain(marked.map(|(_, position)| position))
            .copied()
            .max()
            .unwrap_or(0)
    }
}

impl Lag {
    fn observe(&mut self, elapsed: Duration, interval: Duration, plots: usize) {
        let behind = elapsed > interval;
        match (&mut self.episode, behind) {
            (None, true) => {
                tracing::info!(plots, elapsed_ms = elapsed.as_millis() as u64, "Plots Falling Behind Their Refresh Interval");
                self.episode = Some(Episode {
                    since: time::Instant::now(),
                    refreshes: 1,
                    slowest: elapsed,
                });
            }
            (Some(episode), true) => {
                episode.refreshes += 1;
                episode.slowest = episode.slowest.max(elapsed);
            }
            (Some(episode), false) => {
                tracing::info!(
                    plots,
                    behind_ms = episode.since.elapsed().as_millis() as u64,
                    slow_refreshes = episode.refreshes,
                    slowest_ms = episode.slowest.as_millis() as u64,
                    "Plots Caught Up With Their Refresh Interval"
                );
                self.episode = None;
            }
            (None, false) => {}
        }
    }
}

/* === Public Functions === */

pub async fn handle(context: &Context, request: SnapshotsWatchRequest) -> Result<Output<SnapshotsWatchResponse>> {
    let (mut saved, mut runtime) = (context.host.store().tally(), context.host.changes());
    let mut plots = request.requests.into_iter().map(Plot::new).collect::<Vec<_>>();
    let mut indices = (0..plots.len()).collect::<Vec<_>>();
    remember(context, &mut plots, indices.iter().copied())?;
    let mut selection = SnapshotsListRequest {
        requests: plots.iter().map(|plot| plot.request.clone()).collect(),
        at: request.at,
        page: request.page,
    };
    let storage = context.host.store().storage_settings();
    let mut pacer = Pacer::start(storage.previews.refresh_interval);
    // Data Lags a Plot by Up to a Write Flush and a Refresh Interval in Normal Operation; Only More Is Behind.
    let slack = storage.previews.refresh_interval + storage.write_flush_interval;
    // Keep the Query State off the Watch's Inline Future and Poll Stack.
    let first = Box::pin(list::handle(context, selection.clone())).await?;
    let mut offset =
        crate::host::views::offset(selection.page.as_ref().map_or("", |page| &page.page_token), first.resolved_at.as_ref().unwrap())?;
    let context = context.clone();
    let (sender, output) = mpsc::channel(context.settings.stream_buffer);
    tokio::spawn(async move {
        let mut page = first;
        let mut opening = true;
        let mut observed = vec![0; plots.len()];
        // A Refresh Outlasting the Normal Lag Leaves the Plots Behind by Its Read Time, Reported With Its Page.
        let mut trailing = Duration::ZERO;
        let mut lag = Lag::default();
        loop {
            let cut = page.resolved_at.clone();
            let token = page.next_page_token;
            for envelope in &page.envelopes {
                observed[indices[offset]] = envelope.revision;
                offset += 1;
            }
            let response = SnapshotsWatchResponse {
                updates: page
                    .envelopes
                    .into_iter()
                    .map(|envelope| PlotStreamUpdate {
                        kind: PlotStreamKind::Snapshot as i32,
                        envelope: Some(envelope),
                    })
                    .collect(),
                resolved_at: cut.clone(),
                opening,
                resync_required: None,
                behind_ms: trailing.as_millis() as u64,
            };
            if sender.send(Ok(response)).await.is_err() {
                return;
            }
            if !token.is_empty() {
                selection.at = cut;
                selection.page.get_or_insert_default().page_token = token;
            } else {
                let evaluate = || evaluate(&context, &plots, &observed);
                let refresh = tokio::select! {
                    _ = sender.closed() => return,
                    refresh = behind(&pacer, &mut saved, &mut runtime, evaluate) => refresh,
                };
                let Some(refresh) = refresh else { return };
                pacer = Pacer::start(pacer.interval);
                opening = false;
                // Only Plots Behind Their Own Sources Are Queried and Sent; the Rest Keep Their Frames.
                if let Err(error) = remember(&context, &mut plots, refresh.iter().copied()) {
                    let _ = sender.send(Err(host::status(error))).await;
                    return;
                }
                indices = refresh;
                offset = 0;
                selection.requests = indices.iter().map(|&index| plots[index].request.clone()).collect();
                selection.at = None;
                selection.page.get_or_insert_default().page_token.clear();
            }
            let query = time::Instant::now();
            // A Client Closing Its Watch Cancels the Read in Flight; Nobody Is Left to Receive It. A Read Outlasting
            // the Read Deadline Is Slowness, Not a Failure: Each Deadline It Outlasts Says How Far Behind the Plots Are.
            let mut read = Box::pin(list::read(&context, selection.clone()));
            let mut notices = time::interval_at(query + context.settings.read_timeout, context.settings.read_timeout);
            let read = loop {
                tokio::select! {
                    _ = sender.closed() => return,
                    read = &mut read => break read,
                    _ = notices.tick() => {
                        let notice = SnapshotsWatchResponse {
                            behind_ms: query.elapsed().as_millis() as u64,
                            ..Default::default()
                        };
                        if sender.send(Ok(notice)).await.is_err() {
                            return;
                        }
                    }
                }
            };
            page = match read {
                Ok(page) => page,
                Err(error) => {
                    let _ = sender
                        .send(Ok(SnapshotsWatchResponse {
                            resync_required: Some(Failure {
                                code: "resync_required".into(),
                                message: format!("{ID}: {error}"),
                                ..Default::default()
                            }),
                            ..Default::default()
                        }))
                        .await;
                    return;
                }
            };
            let elapsed = query.elapsed();
            trailing = if elapsed > slack { elapsed } else { Duration::ZERO };
            lag.observe(elapsed, pacer.interval, selection.requests.len());
        }
    });
    Ok(ReceiverStream::new(output))
}

/* === Private Functions === */

fn remember(context: &Context, plots: &mut [Plot], indices: impl Iterator<Item = usize>) -> Result<()> {
    let mut cycles = BTreeMap::new();
    for index in indices {
        let plot = &mut plots[index];
        let Some(cycle) = plot.cycle() else { continue };
        if !cycles.contains_key(cycle) {
            cycles.insert(cycle.to_owned(), context.host.store().cycle_rows(cycle)?);
        }
        plot.members = plot
            .runs(&cycles[cycle])
            .map(|row| {
                let id = &row.snapshot.execution.identifier;
                Ok((id.clone(), context.host.store().accepted_frontier(id)?))
            })
            .collect::<Result<_>>()?;
    }
    Ok(())
}

async fn evaluate(context: &Context, plots: &[Plot], observed: &[u64]) -> WatchProgress {
    if context.host.shutting_down() {
        return WatchProgress::Complete;
    }
    let store = context.host.store();
    let mut cycles = BTreeMap::new();
    for cycle in plots.iter().filter_map(Plot::cycle) {
        if cycles.contains_key(cycle) {
            continue;
        }
        let Ok(rows) = store.cycle_rows(cycle) else { return WatchProgress::Complete };
        let sealed = if rows.iter().all(|row| row.snapshot.state != ExecutionState::Open) {
            crate::host::execution_state::sealed(context, cycle).await.unwrap_or(false)
        } else {
            false
        };
        cycles.insert(cycle, (rows, sealed));
    }
    progress(
        plots,
        observed,
        |execution, plot| store.published(execution, |published| plot.latest(published)).ok().flatten(),
        |execution| store.frontier(execution).ok(),
        &cycles,
    )
}

/// Wait Until Some Plot Is Behind Its Own Sources and the Pacer Allows a Page; Changes Meanwhile Join That Refresh.
/// None Once Every Plot Is Final or the Changes End.
async fn behind<S, F: Future<Output = WatchProgress>>(
    pacer: &Pacer, storage: &mut watch::Receiver<S>, runtime: &mut watch::Receiver<u64>, mut evaluate: impl FnMut() -> F,
) -> Option<Vec<usize>> {
    loop {
        match evaluate().await {
            WatchProgress::Complete => return None,
            // The Interval Runs From the Last Refresh; Changes While It Runs Join That Refresh.
            WatchProgress::Refresh(plots) if pacer.due() => return Some(plots),
            WatchProgress::Refresh(_) => pacer.wait().await,
            // A Change No Watched Plot Reads Costs One Evaluation, a Lookup Without a Query, and Never Delays a Refresh.
            WatchProgress::Waiting => {
                let changed = tokio::select! {
                    changed = storage.changed() => changed,
                    changed = runtime.changed() => changed,
                };
                if changed.is_err() {
                    return None;
                }
            }
        }
    }
}

/// Which Plots Show Less Than Their Own Sources Published.
///
/// `published` reads, without a query, the last position a plot's sources published while its execution takes data,
/// and None once it closed. Only a closed execution, or a plot of saved rows found behind, makes `metadata` read the
/// execution's state and the frontier the plot reads through.
fn progress(
    plots: &[Plot], observed: &[u64], mut published: impl FnMut(&str, &Plot) -> Option<u64>,
    mut metadata: impl FnMut(&str) -> Option<(ExecutionState, u64)>, cycles: &BTreeMap<&str, (Vec<CycleRow>, bool)>,
) -> WatchProgress {
    let mut refresh = Vec::new();
    let mut complete = true;
    for (index, plot) in plots.iter().enumerate() {
        if plot.request.at.is_some() {
            continue;
        }
        let shown = observed[index];
        let Some(execution) = plot.request.scope.as_ref().and_then(|scope| scope.execution_id.as_deref()) else {
            let Some((rows, sealed)) = plot.cycle().and_then(|cycle| cycles.get(cycle)) else {
                continue;
            };
            complete &= *sealed;
            let mut members = plot.members.iter();
            let mut changed = false;
            for row in plot.runs(rows) {
                let id = &row.snapshot.execution.identifier;
                complete &= row.snapshot.state != ExecutionState::Open;
                let latest = published(id, plot).or_else(|| metadata(id).map(|(_, frontier)| frontier));
                changed |= members.next().is_none_or(|(member, through)| member != id || latest.is_some_and(|latest| latest > *through));
            }
            changed |= members.next().is_some();
            if changed {
                refresh.push(index);
            }
            continue;
        };
        if let Some(latest) = published(execution, plot) {
            if latest > shown {
                refresh.push(index);
            }
            complete = false;
            continue;
        }
        let Some((state, frontier)) = metadata(execution) else {
            refresh.push(index);
            continue;
        };
        if frontier > shown {
            refresh.push(index);
        }
        complete &= state != ExecutionState::Open;
    }
    if !refresh.is_empty() {
        WatchProgress::Refresh(refresh)
    } else if complete {
        WatchProgress::Complete
    } else {
        WatchProgress::Waiting
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use tokio::sync::watch;
    use tokio::time::{self, Instant};

    use super::{Lag, Pacer, Plot, WatchProgress, behind, progress};
    use dokime_protocol::host::plots::PlotRequest;
    use dokime_protocol::model::{EvidenceScope, FieldReference};
    use dokime_storage::ExecutionState;
    use harmos_protocol::model::{Position, ReadCut};

    /// A Live Plot of the Execution Under Test.
    fn plot(id: &str, request: PlotRequest) -> Plot {
        Plot::new(PlotRequest {
            plot_id: Some(id.into()),
            scope: Some(EvidenceScope {
                execution_id: Some("execution".into()),
                ..Default::default()
            }),
            window_s: Some(300.0),
            ..request
        })
    }

    #[test]
    fn cycle_plot_waits_for_its_sources_or_membership_and_finishes_at_seal() {
        use dokime_protocol::model::{Origin, PluginRun, origin};
        use dokime_storage::{CycleRow, Execution, ExecutionSnapshot};
        let mut plot = Plot::new(PlotRequest {
            stream: "signal".into(),
            scope: Some(EvidenceScope {
                cycle_id: Some("cycle".into()),
                template_id: Some("supply".into()),
                ..Default::default()
            }),
            ..Default::default()
        });
        plot.members = vec![("a".into(), 9), ("b".into(), 12)];
        let observed = [12];
        let evaluate = |ids: &[&str], latest, state, sealed| {
            let rows = ids
                .iter()
                .map(|id| CycleRow {
                    snapshot: ExecutionSnapshot {
                        execution: Execution {
                            identifier: (*id).into(),
                            origin: Some(Origin {
                                kind: Some(origin::Kind::PluginRun(PluginRun {
                                    template: "supply".into(),
                                    ..Default::default()
                                })),
                            }),
                            ..Default::default()
                        },
                        state,
                        evidence: vec![],
                        samples: vec![],
                        seal: vec![],
                    },
                    case_id: "case".into(),
                    label: String::new(),
                    archived: false,
                })
                .collect();
            progress(
                std::slice::from_ref(&plot),
                &observed,
                |id, _| Some(if id == "a" { latest } else { 12 }),
                |_| unreachable!(),
                &BTreeMap::from([("cycle", (rows, sealed))]),
            )
        };
        let both = ["a", "b"];
        assert_eq!(evaluate(&both, 10, ExecutionState::Open, false), WatchProgress::Refresh(vec![0]));
        assert_eq!(evaluate(&both, 9, ExecutionState::Open, false), WatchProgress::Waiting);
        assert_eq!(evaluate(&both, 13, ExecutionState::Open, false), WatchProgress::Refresh(vec![0]));
        assert_eq!(evaluate(&["a"], 9, ExecutionState::Closed, false), WatchProgress::Refresh(vec![0]));
        assert_eq!(evaluate(&["a", "b", "c"], 9, ExecutionState::Open, false), WatchProgress::Refresh(vec![0]));
        assert_eq!(evaluate(&both, 9, ExecutionState::Sealed, false), WatchProgress::Waiting);
        assert_eq!(evaluate(&both, 9, ExecutionState::Sealed, true), WatchProgress::Complete);
    }

    #[test]
    fn slow_refreshes_form_one_episode_until_one_keeps_up() {
        let interval = Duration::from_millis(250);
        let mut lag = Lag::default();
        lag.observe(Duration::from_millis(100), interval, 2);
        assert!(lag.episode.is_none());
        lag.observe(Duration::from_millis(400), interval, 2);
        lag.observe(Duration::from_millis(900), interval, 2);
        lag.observe(Duration::from_millis(300), interval, 2);
        let episode = lag.episode.as_ref().expect("Stay Behind While Refreshes Outlast the Interval");
        assert_eq!((episode.refreshes, episode.slowest), (3, Duration::from_millis(900)));
        lag.observe(Duration::from_millis(100), interval, 2);
        assert!(lag.episode.is_none(), "End the Episode Once a Refresh Keeps Up");
    }

    /// Refreshing Plots Show Every Position Published So Far.
    fn shown(refresh: &[usize], observed: &mut [u64], published: &BTreeMap<String, u64>) {
        for index in refresh {
            observed[*index] = published.values().copied().max().unwrap_or(0);
        }
    }

    #[test]
    fn sealed_watch_refreshes_until_every_plot_reaches_its_final_frontier() {
        let plots = ["first", "last"].map(|id| plot(id, PlotRequest::default()));
        let mut observed = [3, 3];
        let closed = |_: &str, _: &Plot| None;
        assert_eq!(progress(&plots, &observed, closed, |_| Some((ExecutionState::Open, 3)), &BTreeMap::new()), WatchProgress::Waiting);

        // Seal After Delivering a Pre-Seal Page, Then Drain Every Final Page.
        assert_eq!(
            progress(&plots, &observed, closed, |_| Some((ExecutionState::Sealed, 5)), &BTreeMap::new()),
            WatchProgress::Refresh(vec![0, 1])
        );
        observed[0] = 5;
        assert_eq!(
            progress(&plots, &observed, closed, |_| Some((ExecutionState::Sealed, 5)), &BTreeMap::new()),
            WatchProgress::Refresh(vec![1])
        );
        observed[1] = 5;
        assert_eq!(progress(&plots, &observed, closed, |_| Some((ExecutionState::Sealed, 5)), &BTreeMap::new()), WatchProgress::Complete);
    }

    #[test]
    fn uncut_plots_follow_published_rows_and_cut_plots_stop_at_their_cut() {
        let mut saved = plot("saved", PlotRequest { stream: "a".into(), ..Default::default() });
        saved.request.window_s = None;
        let cut = ReadCut {
            positions: vec![Position { sequence: 150, ..Default::default() }],
            ..Default::default()
        };
        let cut = plot(
            "cut",
            PlotRequest {
                stream: "a".into(),
                at: Some(cut),
                ..Default::default()
            },
        );
        let plots = [saved, cut];
        let observed = [150, 150];

        // A Pending Row Refreshes a Plot Without a Live Window at Once, and a Cut Plot Never Reads Past Its Cut.
        let pending = |_: &str, _: &Plot| Some(160);
        assert_eq!(progress(&plots[1..], &observed, pending, |_| unreachable!(), &BTreeMap::new()), WatchProgress::Complete);
        assert_eq!(
            progress(&plots, &observed, pending, |_| Some((ExecutionState::Open, 150)), &BTreeMap::new()),
            WatchProgress::Refresh(vec![0])
        );
        let current = |_: &str, _: &Plot| Some(150);
        assert_eq!(progress(&plots, &observed, current, |_| Some((ExecutionState::Open, 150)), &BTreeMap::new()), WatchProgress::Waiting);
    }

    #[test]
    fn only_plots_reading_a_published_stream_or_record_refresh() {
        let a = FieldReference::new("a");
        let b = FieldReference::new("b");
        let plots = [
            plot("a", PlotRequest { stream: "a".into(), ..Default::default() }),
            plot("b", PlotRequest { stream: "b".into(), ..Default::default() }),
            plot(
                "xy",
                PlotRequest {
                    x_expression: Some(a.field("x")),
                    y_expressions: vec![b.field("y")],
                    ..Default::default()
                },
            ),
            plot(
                "sampled",
                PlotRequest {
                    y_expressions: vec![FieldReference::new("c").field("value").at("event", None)],
                    ..Default::default()
                },
            ),
            plot(
                "marked",
                PlotRequest {
                    stream: "d".into(),
                    marker_record_types: vec!["phase.*".into()],
                    ..Default::default()
                },
            ),
            Plot::new(PlotRequest {
                plot_id: Some("step".into()),
                stream: "e".into(),
                scope: Some(EvidenceScope {
                    execution_id: Some("execution".into()),
                    step_id: Some("step".into()),
                    ..Default::default()
                }),
                window_s: Some(300.0),
                ..Default::default()
            }),
        ];
        let mut observed = vec![0; plots.len()];
        let mut published = BTreeMap::new();
        for (source, refreshed) in [
            ("a", vec![0, 2]),
            ("b", vec![1, 2]),
            ("record:event", vec![3]),
            ("c", vec![3]),
            ("record:phase.started", vec![4]),
            ("step:end", vec![5]),
            ("record:unrelated", vec![]),
        ] {
            published.insert(source.to_owned(), published.len() as u64 + 1);
            let progress =
                progress(&plots, &observed, |_, plot| Some(plot.latest(&published)), |_| panic!("Read No Execution"), &BTreeMap::new());
            if refreshed.is_empty() {
                assert_eq!(progress, WatchProgress::Waiting, "{source}");
            } else {
                assert_eq!(progress, WatchProgress::Refresh(refreshed.clone()), "{source}");
            }
            shown(&refreshed, &mut observed, &published);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn refreshes_keep_their_interval_coalesce_changes_and_follow_slow_pages_at_once() {
        let plots = ["a", "b"].map(|stream| {
            plot(
                stream,
                PlotRequest {
                    stream: stream.into(),
                    ..Default::default()
                },
            )
        });
        let interval = Duration::from_millis(200);
        for (page, expected) in [(50, [0, 200, 400, 600]), (300, [0, 300, 600, 900])] {
            let published = Arc::new(Mutex::new(BTreeMap::new()));
            let (change, changed) = watch::channel(0);
            let change = Arc::new(change);
            let (_runtime, runtime) = watch::channel(0);
            let (mut changed, mut runtime) = (changed, runtime);
            let mut observed = [0, 0];
            let evaluate = |observed: &[u64]| {
                progress(
                    &plots,
                    observed,
                    |_, plot| Some(plot.latest(&published.lock().unwrap())),
                    |_| panic!("Read No Execution"),
                    &BTreeMap::new(),
                )
            };
            let source = |source: &'static str| {
                let (published, change) = (published.clone(), change.clone());
                move || {
                    *published.lock().unwrap().entry(source.to_owned()).or_insert(0) += 1;
                    change.send_modify(|revision| *revision += 1);
                }
            };
            // Stream A Publishes Every 10 ms Between Pages, Far More Often Than Pages; B Never Does Meanwhile.
            let a = source("a");
            let publisher = tokio::spawn(async move {
                let mut ticks = time::interval_at(Instant::now() + Duration::from_millis(5), Duration::from_millis(10));
                loop {
                    ticks.tick().await;
                    a();
                }
            });
            let origin = Instant::now();
            let mut starts = Vec::new();
            let mut pacer = Pacer::start(interval);
            for _ in 0..4 {
                starts.push((Instant::now() - origin).as_millis());
                time::sleep(Duration::from_millis(page)).await;
                let refresh = behind(&pacer, &mut changed, &mut runtime, || std::future::ready(evaluate(&observed))).await.unwrap();
                pacer = Pacer::start(pacer.interval);
                assert_eq!(refresh, [0]);
                shown(&refresh, &mut observed, &published.lock().unwrap());
            }
            publisher.abort();
            assert_eq!(starts, expected);

            // An Unrelated Source Costs One Evaluation Without Delaying B, Which Refreshes Alone as Soon as It Publishes.
            let (unrelated, b) = (source("c"), source("b"));
            let quiet = Instant::now();
            tokio::spawn(async move {
                time::sleep(Duration::from_millis(100)).await;
                unrelated();
                time::sleep(Duration::from_millis(150)).await;
                b();
            });
            assert_eq!(behind(&pacer, &mut changed, &mut runtime, || std::future::ready(evaluate(&observed))).await.unwrap(), [1]);
            assert_eq!(quiet.elapsed(), Duration::from_millis(250));
        }
    }
}

crate::native::download!(SnapshotsWatchRequest, SnapshotsWatchResponse, "dokime.host.v1.plots", "Snapshots", "Watch");
