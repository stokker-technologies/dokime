/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Evidence Records Watch

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use harmos_protocol::model::{Failure, Position, ReadCut};

// Local Imports
use crate::{
    Result,
    host::{Context, Output},
};
use dokime_protocol::host::evidence::RecordsListRequest;
use dokime_protocol::host::evidence::RecordsWatchRequest;
use dokime_protocol::host::evidence::RecordsWatchResponse;
use dokime_protocol::host::evidence::record_scope;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.evidence.Records/Watch";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: RecordsWatchRequest) -> Result<Output<RecordsWatchResponse>> {
    let mut changes = context.host.store().subscribe_evidence();
    let mut runtime = context.host.changes();
    // A Watch Resumes After the Cut Its Client Holds; Without One It Replays the Current History From Its Start.
    let mut after = Some(match request.at {
        Some(at) => at,
        None => ReadCut {
            positions: vec![Position {
                sequence: 0,
                ..context.host.store().current_evidence_position()?
            }],
            revisions: Vec::new(),
        },
    });
    let mut selection = RecordsListRequest {
        scope: request.scope,
        record_type: request.record_type,
        versions: request.versions,
        between: request.between,
        step: request.step,
        selection: request.selection,
        page: request.page,
        ..Default::default()
    };
    let interval = context.host.store().storage_settings().previews.refresh_interval;
    let first = crate::host::evidence::records::list::read_page(context, selection.clone(), after.as_ref())?;
    let context = context.clone();
    let (sender, output) = tokio::sync::mpsc::channel(context.settings.stream_buffer);
    tokio::spawn(async move {
        let work = async {
            let mut page = first;
            let mut opening = true;
            let mut started = tokio::time::Instant::now();
            loop {
                let cut = page.resolved_at.clone();
                let token = page.next_page_token;
                // Only a Frame Completing Its Cut Names It, So a Client Resumes After Records It Already Holds.
                let frame = RecordsWatchResponse {
                    records: page.records,
                    resolved_at: if token.is_empty() { cut.clone() } else { None },
                    opening,
                    resync_required: None,
                };
                if sender.send(Ok(frame)).await.is_err() {
                    return Ok::<(), crate::Error>(());
                }
                if !token.is_empty() {
                    selection.at = cut;
                    selection.page.get_or_insert_default().page_token = token;
                } else {
                    let execution = selection
                        .selection
                        .as_ref()
                        .and_then(|selection| selection.scope.as_ref())
                        .and_then(|scope| scope.execution_id.clone())
                        .or_else(|| match selection.scope.as_ref().and_then(|scope| scope.kind.as_ref()) {
                            Some(record_scope::Kind::Execution(id)) => Some(id.clone()),
                            _ => None,
                        });
                    if execution.as_deref().is_some_and(|id| {
                        context.host.store().metadata(id).is_ok_and(|cut| cut.state != dokime_storage::ExecutionState::Open)
                    }) {
                        return Ok(());
                    }
                    after = cut;
                    opening = false;
                    selection.at = None;
                    selection.page.get_or_insert_default().page_token.clear();
                    // The Host's Shutdown Ends the Watch Even While Storage Stays Unchanged.
                    loop {
                        tokio::select! {
                            _ = sender.closed() => return Ok(()),
                            changed = changes.changed() => if changed.is_err() { return Ok(()); },
                            changed = runtime.changed() => if changed.is_err() || context.host.shutting_down() { return Ok(()); } else { continue },
                        }
                        if context.host.shutting_down() {
                            return Ok(());
                        }
                        // While No Evidence Follows the Cut Sent and the Execution Stays Open, No Record Can Appear.
                        let store = context.host.store();
                        let sent = after.as_ref().and_then(|cut| cut.positions.first());
                        if !(store.current_evidence_position().is_ok_and(|position| sent == Some(&position))
                            && execution
                                .as_deref()
                                .is_none_or(|id| store.frontier(id).is_ok_and(|(state, _)| state == dokime_storage::ExecutionState::Open)))
                        {
                            break;
                        }
                    }
                    // Changes Within the Refresh Interval of the Last Read Join One Read.
                    tokio::select! {
                        _ = sender.closed() => return Ok(()),
                        () = tokio::time::sleep_until(started + interval) => {},
                    }
                    changes.borrow_and_update();
                    started = tokio::time::Instant::now();
                }
                match crate::host::evidence::records::list::read_page(&context, selection.clone(), after.as_ref()) {
                    Ok(next) => page = next,
                    Err(error) => {
                        let _ = sender
                            .send(Ok(RecordsWatchResponse {
                                resync_required: Some(Failure {
                                    code: "resync_required".into(),
                                    message: format!("Watch Records: {error}"),
                                    ..Default::default()
                                }),
                                ..Default::default()
                            }))
                            .await;
                        return Ok(());
                    }
                }
            }
        };
        match tokio::time::timeout(context.settings.watch_timeout, work).await {
            Ok(Err(error)) => {
                let _ = sender.send(Err(crate::host::status(error))).await;
            }
            Err(_) => {
                let _ = sender.try_send(Err(tonic::Status::deadline_exceeded("Watch Records: Reopen After Its Deadline")));
            }
            _ => (),
        }
    });
    Ok(tokio_stream::wrappers::ReceiverStream::new(output))
}

/* === Private Functions === */

/* === Tests === */

crate::native::download!(RecordsWatchRequest, RecordsWatchResponse, "dokime.host.v1.evidence", "Records", "Watch");
