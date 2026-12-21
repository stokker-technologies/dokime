/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Plugin Traceability Has Independent Revisions and Paged Retained Reads

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;
use std::error::Error;

// Third Party Imports
use harmos_protocol::host::{PluginState, plugin_placement};
use harmos_protocol::model::PageRequest;
use tokio::time;
use tonic::transport::Endpoint;

// Local Imports
use super::client_runs_thermal_suite_over_grpc::HostProcess;
use super::support;
use dokime::EvidenceScope;
use dokime::MapValue;
use dokime::Metadata;
use dokime_client_internal::Client;
use dokime_client_internal::CyclesCreateOptions;
use dokime_client_internal::EvidenceTraceabilityGetOptions;
use dokime_client_internal::EvidenceTraceabilityWatchOptions;
use dokime_client_internal::ExecutionsProgressWatchOptions;
use dokime_runtime::PluginProcess;
use harmos_protocol::host::PluginPlacement;
use harmos_protocol::host::PluginRemote;
use harmos_protocol::host::PluginValue;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */

#[test]
fn client_observes_revisioned_traceability() -> Result<(), Box<dyn Error>> {
    super::support::run(Box::pin(async {
        time::timeout(support::SYSTEM_HANG_GUARD, async {
            // Start the Host and Run a Real Plugin Until Its Prompt
            let root = support::tempdir()?;
            let process = HostProcess::start(root.path()).await?;
            let settings = support::settings();
            let mut plugin = PluginProcess::start(&support::content_fixture()?, true, &settings.placement).await?;
            let channel = Endpoint::from_shared(process.url.clone())?.connect().await?;
            let host = Client::from_channel(channel.clone(), support::client_settings())?;
            let client = Client::from_channel(channel.clone(), support::client_settings())?;
            let entry = host
                .plugins
                .create(
                    "content",
                    PluginPlacement {
                        kind: Some(plugin_placement::Kind::Remote(PluginRemote { url: plugin.endpoint().into() })),
                    },
                    PluginValue { enabled: true },
                )
                .await?;
            super::support::plugin_state(&host.plugins, entry, PluginState::Ready).await?;
            let cases = super::support::materialize(&host, "content", "content.traceability", HashMap::new()).await?;
            let cycle = Client::from_channel(channel.clone(), super::support::client_settings())?
                .cycles
                .clone()
                .create_with(
                    cases.into_iter().map(|case| case.origin.unwrap()).collect(),
                    Metadata {
                        label: "Story Cycle".into(),
                        ..Default::default()
                    },
                    true,
                    String::new(),
                    "",
                    CyclesCreateOptions {
                        request_id: Some(uuid::Uuid::now_v7().to_string()),
                        ..Default::default()
                    },
                )
                .await?;
            let admitted = Client::from_channel(channel.clone(), super::support::client_settings())?
                .executions
                .clone()
                .list(cycle.cycle.unwrap().cycle_id, Default::default(), Default::default(), Default::default())
                .await?;
            let name = admitted.executions[0].summary.as_ref().unwrap().execution_id.clone();
            let mut progress = client
                .executions
                .progress
                .watch_with(name.clone(), ExecutionsProgressWatchOptions { at: None, ..Default::default() })
                .await?;
            loop {
                let Some(frame) = progress.next().await? else {
                    let execution = client.executions.get(name.clone()).await?.execution;
                    let outcome = execution.and_then(|execution| execution.outcome);
                    return Err(format!("Watch Traceability: Execution Ended Before Its Prompt: {outcome:?}").into());
                };
                if frame.phase == "prompt" {
                    break;
                }
            }
            let scope = EvidenceScope {
                execution_id: Some(name.clone()),
                template_id: Some("content.traceability".into()),
                suite_id: Some("content".into()),
                ..Default::default()
            };

            // Page a Stable Opening and Reject Continuations for a Different Selection
            let traceability = &client.evidence.traceability;
            let request = EvidenceTraceabilityGetOptions {
                scope: Some(scope.clone()),
                page: Some(PageRequest { page_size: 1, ..Default::default() }),
                ..Default::default()
            };
            let mut options = request.clone();
            let mut pages = Vec::new();
            loop {
                let page = traceability.get_with(options.clone()).await?;
                assert_eq!(page.snapshots.len(), 1);
                assert_eq!(page.snapshots[0].entries.len(), 1);
                if pages.is_empty() {
                    assert!(!page.next_page_token.is_empty());
                    options.at = page.resolved_at.clone();
                }
                assert_eq!(page.resolved_at, options.at);
                let token = page.next_page_token.clone();
                pages.push((options.clone(), page));
                if token.is_empty() {
                    break;
                }
                options.page.as_mut().unwrap().page_token = token;
            }
            let snapshots = pages.iter().map(|(_, page)| &page.snapshots[0]);
            let find = |id: &str| snapshots.clone().find(|row| row.entries[0].metadata.as_ref().unwrap().identifier == id);
            let serial = find("serial").ok_or("Missing Serial")?;
            let batch = find("batch").ok_or("Missing Batch")?;
            assert!(serial.scope.as_ref().unwrap().origin.is_some());
            assert_ne!(serial.revision, batch.revision);

            let mut wrong = pages[1].0.clone();
            wrong.scope.as_mut().unwrap().step_id = Some("different-step".into());
            assert!(traceability.get_with(wrong).await.is_err());
            let mut tiny = request;
            tiny.page.as_mut().unwrap().max_bytes = 1;
            assert!(traceability.get_with(tiny).await.is_err());

            // Observe the Replacement and Cancel Only the Observer
            let mut watch = traceability
                .watch_with(
                    scope,
                    EvidenceTraceabilityWatchOptions {
                        at: options.at.clone(),
                        ..Default::default()
                    },
                )
                .await?;
            let opening = watch.next().await?.ok_or("Watch Traceability: Missing Opening")?;
            assert!(opening.opening);
            assert!(opening.snapshots.iter().eq(snapshots));
            let prompt = host.prompts.list(name.clone(), true).await?.prompts[0].prompt.as_ref().unwrap().prompt_id.clone();
            host.prompts.answers.create(prompt, "continue", MapValue::default(), true).await?;
            loop {
                let frame = watch.next().await?.ok_or("Watch Traceability: Missing Replacement")?;
                if let Some(row) = frame.snapshots.iter().find(|row| row.entries[0].metadata.as_ref().unwrap().identifier == "serial") {
                    assert!(!frame.opening);
                    assert!(row.entries[0].source.is_empty() && row.entries[0].unit.is_empty());
                    assert!(row.entries[0].metadata.as_ref().unwrap().label.is_empty());
                    assert!(row.entries[0].metadata.as_ref().unwrap().attributes.is_empty());
                    assert_ne!(row.revision, serial.revision);
                    break;
                }
            }
            drop(watch);
            while progress.next().await?.is_some() {}
            for (pinned, page) in &pages {
                assert_eq!(&traceability.get_with(pinned.clone()).await?, page);
            }
            let mut foreign = pages[0].0.clone();
            foreign.at.as_mut().unwrap().positions[0].history.as_mut().unwrap().store = "another-store".into();
            assert!(traceability.get_with(foreign).await.is_err());
            process.close().await?;

            // Retain the Same Scoped Pages Across a Host Restart
            let process = HostProcess::start(root.path()).await?;
            let channel = Endpoint::from_shared(process.url.clone())?.connect().await?;
            let client = Client::from_channel(channel, support::client_settings())?;
            for (pinned, page) in pages {
                assert_eq!(client.evidence.traceability.get_with(pinned).await?, page);
            }
            process.close().await?;
            plugin.close().await?;
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}
