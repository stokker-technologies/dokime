/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Client Observes Runtime State

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;
use std::error::Error;
use std::time::Duration;

// Third Party Imports
use harmos_protocol::host::plugin_placement;
use tonic::transport::Endpoint;

// Local Imports
use super::client_runs_thermal_suite_over_grpc::HostProcess;
use dokime::CapturedRecordSelection;
use dokime::EvidenceScope;
use dokime::MapValue;
use dokime_client_internal::BackendOverviewGetOptions;
use dokime_client_internal::BackendOverviewWatchOptions;
use dokime_client_internal::Client;
use dokime_client_internal::EvidenceRecordsWatchOptions;
use dokime_client_internal::EvidenceTraceabilityGetOptions;
use dokime_client_internal::ExecutionMode;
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
fn watches_end_cleanly_at_their_deadline_without_logging_a_failure() -> Result<(), Box<dyn Error>> {
    use super::support;
    use dokime_runtime::services;

    dokime_test_support::credentials::run_paused(Box::pin(async {
        let root = support::tempdir()?;
        let timeout = Duration::from_secs(5);
        let settings = services::ClientSettings {
            watch_timeout: timeout,
            ..support::service_settings()
        };
        let server = services::serve("127.0.0.1:0".parse()?, root.path(), support::settings(), settings).await?;
        let channel = Endpoint::from_shared(format!("http://{}", server.endpoint()))?.connect().await?;
        let client = Client::from_channel(channel, support::client_settings())?;
        let log = tempfile::tempfile()?;
        let subscriber = tracing_subscriber::fmt().with_max_level(tracing::Level::WARN).with_writer(log.try_clone()?).finish();
        let _guard = tracing::subscriber::set_default(subscriber);

        // Observe Both a Host Watch and a Forwarded Harmos Watch Through Their Final gRPC Status.
        let mut overview = client.backend.overview.watch().await?;
        let mut plugins = client.plugins.watch().await?;
        assert!(overview.next().await?.unwrap().opening);
        assert!(plugins.next().await?.is_some());
        tokio::time::pause();
        tokio::time::advance(timeout).await;
        tokio::time::resume();
        assert!(overview.next().await?.is_none());
        assert!(plugins.next().await?.is_none());
        assert_eq!(log.metadata()?.len(), 0);
        server.close().await?;
        Ok(())
    }))
}

#[test]
fn client_observes_runtime_state() -> Result<(), Box<dyn Error>> {
    super::support::run(Box::pin(async {
        tokio::time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            // Observe the Initial State Before Adding a Plugin
            let root = super::support::tempdir()?;
            let settings = super::support::settings();
            let mut plugin = PluginProcess::start(&super::support::thermal_fixture()?, true, &settings.placement).await?;
            let process =
                HostProcess::start_with_clock(root.path(), &[("USERNAME", "Host User".into()), ("USER", "Host User".into())], true).await?;
            let channel = Endpoint::from_shared(process.url.clone())?.connect().await?;
            let client = Client::from_channel(channel.clone(), super::support::client_settings())?;
            let observation = Client::from_channel(channel.clone(), super::support::client_settings())?.backend.overview.clone();
            let initial = observation.get().await?;
            assert!(initial.overview.as_ref().unwrap().cycle_summaries.is_empty());
            let mut watch = observation
                .watch_with(BackendOverviewWatchOptions {
                    at: initial.resolved_at.clone(),
                    ..Default::default()
                })
                .await?;
            let opening = watch.next().await?.unwrap();
            assert!(opening.opening);
            assert_eq!(opening.overview, initial.overview);
            let mut invalid = initial.resolved_at.unwrap();
            invalid.revisions[0].revision.push(0);
            assert!(observation.get_with(BackendOverviewGetOptions { at: Some(invalid), ..Default::default() }).await.is_err());
            let entry = client
                .plugins
                .create(
                    "thermal",
                    PluginPlacement {
                        kind: Some(plugin_placement::Kind::Remote(PluginRemote { url: plugin.endpoint().into() })),
                    },
                    PluginValue { enabled: true },
                )
                .await?;
            super::support::plugin_state(&client.plugins, entry, harmos_protocol::host::PluginState::Ready).await?;
            loop {
                let changed = watch.next().await?.ok_or("Observe Ready Plugin: Overview Watch Closed Before Admission")?;
                assert!(!changed.opening);
                if let Some(failure) = changed.resync_required {
                    return Err(format!("Observe Ready Plugin: {failure:?}").into());
                }
                let count = changed.overview.ok_or("Observe Ready Plugin: Overview Watch Returned No Snapshot")?.test_suite_count;
                if count == 0 {
                    continue;
                }
                assert_eq!(count, 1);
                break;
            }
            let cases = super::support::materialize(&client, "thermal.thermal", "thermal.thermal.cycle", HashMap::new()).await?;
            let cycle = super::support::admit(&client, cases).await?;
            let identifier = cycle[0].clone();
            // Admission Started the Run, Queued or Running; Starting It Again Returns That Run, in Its Mode Only.
            let started = client.executions.start(identifier.clone(), ExecutionMode::Automatic, "Retry").await?;
            assert_eq!(started.execution.as_ref().unwrap().summary.as_ref().unwrap().operator, "Host User");
            assert!(started.execution.is_some_and(|execution| execution.controls.is_some_and(|controls| controls.request_id.is_some())));
            assert!(client.executions.start(identifier.clone(), ExecutionMode::Interactive, "").await.is_err());
            let mut progress = Client::from_channel(channel.clone(), super::support::client_settings())?
                .executions
                .progress
                .clone()
                .watch_with(identifier.clone(), ExecutionsProgressWatchOptions { at: None, ..Default::default() })
                .await?;
            while let Some(frame) = progress.next().await? {
                if frame.phase == "prompt" {
                    break;
                }
            }
            let shell = observation.get().await?.overview.unwrap();
            assert_eq!(shell.test_suite_count, 1);
            assert_eq!(shell.cycle_summaries[0].cycle_id, client.executions.get(identifier.clone()).await?.execution.unwrap().cycle_id);
            assert_eq!(shell.evidence_counts.unwrap().prompts, 1);
            let traceability = Client::from_channel(channel, super::support::client_settings())?
                .evidence
                .traceability
                .clone()
                .get_with(EvidenceTraceabilityGetOptions {
                    scope: Some(EvidenceScope {
                        execution_id: Some(identifier.clone()),
                        ..Default::default()
                    }),
                    ..Default::default()
                })
                .await?;
            let mut entries = traceability.snapshots.iter().flat_map(|row| &row.entries);
            assert!(entries.any(|entry| entry.metadata.as_ref().is_some_and(|metadata| metadata.identifier == "dokime.version")));
            let mut cancelled = observation.watch().await?;
            cancelled.next().await?.unwrap();
            drop(cancelled);
            assert!(client.executions.get(identifier.clone()).await?.execution.unwrap().controls.unwrap().running);
            let prompt = client.prompts.list(identifier.clone(), true).await?.prompts[0].prompt.as_ref().unwrap().prompt_id.clone();
            client.prompts.answers.create(prompt, "Yes", MapValue::default(), true).await?;
            let mut terminal = false;
            while let Some(frame) = progress.next().await? {
                terminal |= frame.sealed;
            }
            assert!(terminal);

            // Closing the Host Ends Every Open Watch Cleanly, the Overview After Reporting Its Shutdown
            let scope = EvidenceScope {
                execution_id: Some(identifier.clone()),
                ..Default::default()
            };
            let mut traceability = client.evidence.traceability.watch(scope).await?;
            assert!(traceability.next().await?.is_some_and(|frame| frame.opening));
            let options = EvidenceRecordsWatchOptions {
                versions: Some(Vec::new()),
                between: Some(Default::default()),
                selection: Some(CapturedRecordSelection {
                    scope: Some(EvidenceScope {
                        execution_id: Some(identifier.clone()),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let mut records = client.evidence.records.watch_with(String::new(), options.clone()).await?;
            let opened = records.next().await?.unwrap();
            assert!(opened.opening && !opened.records.is_empty());

            // A Watch Reopened at the Cut Its Client Holds Delivers Only Later Records
            let at = opened.resolved_at;
            let mut resumed = client.evidence.records.watch_with(String::new(), EvidenceRecordsWatchOptions { at, ..options }).await?;
            assert!(resumed.next().await?.is_some_and(|frame| frame.opening && frame.records.is_empty()));
            process.close().await?;
            let mut stopped = false;
            while let Some(frame) = watch.next().await? {
                stopped |= frame.overview.as_ref().is_some_and(|overview| overview.shutting_down);
            }
            assert!(stopped);
            while traceability.next().await?.is_some() {}
            while records.next().await?.is_some() {}
            while resumed.next().await?.is_some() {}
            plugin.close().await?;
            Ok::<_, Box<dyn Error>>(())
        })
        .await?
    }))
}
