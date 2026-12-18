/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Backend Overview Watch

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use harmos_protocol::model::Failure;
use tokio::sync::mpsc;
use tokio::time;
use tokio_stream::wrappers::ReceiverStream;
use tonic::Status;

// Local Imports
use crate::Result;
use crate::host::backend::overview::get;
use crate::host::{Context, Output};
use dokime_protocol::host::backend::{OverviewWatchRequest, OverviewWatchResponse, RuntimeShellSnapshot};
use harmos_protocol::model::ReadCut;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.backend.Overview/Watch";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: OverviewWatchRequest) -> Result<Output<OverviewWatchResponse>> {
    crate::host::complete(ID, context.settings.watch_timeout, async {
        let mut runtime = context.host.changes();
        let mut tally = context.host.store().tally();
        // Evidence Saved While the First Shell Builds Rebuilds It on the First Wake.
        let mut kinds = tally.borrow_and_update().kinds.clone();
        let first = get::resolve(context, request.at.as_ref(), get::shell(context)).await?;
        // A Shell Read at `at` May Be Stale, So the First Wake Rebuilds It.
        let mut retained = request.at.is_some();
        let interval = context.host.store().storage_settings().previews.refresh_interval;
        let context = context.clone();
        let (sender, output) = mpsc::channel(context.settings.stream_buffer);
        tokio::spawn(async move {
            let work = async {
                let (mut overview, mut cut, _) = first;
                let mut opening = true;
                let mut started = time::Instant::now();
                loop {
                    // The Watch Ends After Sending a Snapshot Read While the Host Shuts Down, Never Before.
                    let stopping = overview.shutting_down;
                    let response = OverviewWatchResponse {
                        overview: Some(overview.clone()),
                        resolved_at: Some(cut),
                        opening,
                        resync_required: None,
                    };
                    if sender.send(Ok(response)).await.is_err() || stopping {
                        return;
                    }
                    // Lifecycle and Evidence Changes Rebuild the Shell; Saved Samples Alone Only Recount It.
                    let rebuild = std::mem::take(&mut retained)
                        | tokio::select! {
                            _ = sender.closed() => return,
                            changed = runtime.changed() => if changed.is_err() { return } else { true },
                            changed = tally.changed() => if changed.is_err() { return } else { false },
                        };
                    // Changes Within the Refresh Interval of the Last Frame Join One Frame, So a Burst of Logs or Sample
                    // Flushes Costs One Shell.
                    tokio::select! {
                        _ = sender.closed() => return,
                        () = time::sleep_until(started + interval) => {},
                    }
                    let rebuild = rebuild | runtime.has_changed().unwrap_or(true);
                    runtime.borrow_and_update();
                    started = time::Instant::now();
                    opening = false;
                    let (counts, rebuild) = {
                        let current = tally.borrow_and_update();
                        let rebuild = rebuild || current.kinds != kinds;
                        kinds.clone_from(&current.kinds);
                        (get::counted(&current), rebuild)
                    };
                    let current = async {
                        if rebuild {
                            return get::shell(&context).await;
                        }
                        Ok(RuntimeShellSnapshot {
                            evidence_counts: Some(counts),
                            ..overview
                        })
                    };
                    // Frames Are Never Held, So They Carry Only Their Position: Hashing a View Nobody Can Read Back Is Waste.
                    let current = async {
                        let position = context.host.store().evidence_position(None)?;
                        let overview = current.await?;
                        Ok::<_, crate::Error>((
                            overview,
                            ReadCut {
                                positions: vec![position],
                                revisions: Vec::new(),
                            },
                        ))
                    };
                    (overview, cut) = match current.await {
                        Ok(frame) => frame,
                        Err(error) => {
                            tracing::warn!(error = %error, "Publish Runtime Overview: Resynchronize the Watch After Its Snapshot Failed");
                            let _ = sender
                                .send(Ok(OverviewWatchResponse {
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
                }
            };
            if time::timeout(context.settings.watch_timeout, work).await.is_err() {
                let _ = sender.try_send(Err(Status::deadline_exceeded(format!("{ID}: Reopen After Its Deadline"))));
            }
        });
        Ok(ReceiverStream::new(output))
    })
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::download!(OverviewWatchRequest, OverviewWatchResponse, "dokime.host.v1.backend", "Overview", "Watch");
