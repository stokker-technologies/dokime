/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Client Upgrades a Managed Plugin That Declares Streams

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::error::Error;

// Third Party Imports
use sha2::{Digest, Sha256};
use tonic::transport::Endpoint;

// Local Imports
use super::client_runs_thermal_suite_over_grpc::HostProcess;
use super::support;
use super::support::bundles::{bundle, upload};
use dokime::{EvidenceScope, MapValue};
use dokime_client_internal::{Client, EvidenceSamplesListOptions, PluginsWatchOptions};
use dokime_protocol::host::evidence::SampleRow;
use dokime_protocol::host::{PluginManaged, PluginPlacement, PluginState, PluginValue, plugin_placement};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

async fn placement(client: &Client, archive: Vec<u8>) -> Result<PluginPlacement, Box<dyn Error>> {
    let sha256 = Sha256::digest(&archive).to_vec();
    let content = upload(client, archive).await?;
    Ok(PluginPlacement {
        kind: Some(plugin_placement::Kind::Managed(PluginManaged { content: Some(content), sha256 })),
    })
}

// Run One Thermal Cycle to Completion, Answering Its Operator Prompts.
async fn run(client: &Client) -> Result<String, Box<dyn Error>> {
    let cases = support::materialize(client, "thermal.thermal", "thermal.thermal.cycle", Default::default()).await?;
    let execution = support::admit(client, vec![cases[0].clone()]).await?.remove(0);
    let mut progress = client.executions.progress.watch(execution.clone()).await?;
    while let Some(frame) = progress.next().await? {
        if frame.phase != "prompt" {
            continue;
        }
        for prompt in client.prompts.list(execution.clone(), true).await?.prompts {
            client.prompts.answers.create(prompt.prompt.unwrap().prompt_id, "0", MapValue::default(), true).await?;
        }
    }
    Ok(execution)
}

async fn temperatures(client: &Client, execution: &str) -> Result<Vec<SampleRow>, Box<dyn Error>> {
    let scope = EvidenceScope {
        execution_id: Some(execution.into()),
        ..Default::default()
    };
    let mut samples = Vec::new();
    let mut options = EvidenceSamplesListOptions {
        between: Some(Default::default()),
        ..Default::default()
    };
    loop {
        let page = client.evidence.samples.list_with(scope.clone(), vec!["thermal.temperature".into()], options.clone()).await?;
        samples.extend(page.samples);
        if page.next_page_token.is_empty() {
            return Ok(samples);
        }
        options.at = page.resolved_at;
        options.page.get_or_insert_default().page_token = page.next_page_token;
    }
}

/* === Tests === */

#[test]
fn client_upgrades_managed_plugin_with_streams() -> Result<(), Box<dyn Error>> {
    support::run(Box::pin(async {
        tokio::time::timeout(support::SYSTEM_HANG_GUARD, async {
            // Record an Execution With the First Bundle
            let executable = std::fs::read(support::thermal_fixture()?)?;
            let root = support::tempdir()?;
            let credential_root = support::tempdir()?;
            let credentials = support::CredentialStore::start(credential_root.path()).await?;
            let process = HostProcess::start_with_environment(root.path(), &credentials.environment).await?;
            let channel = Endpoint::from_shared(process.url.clone())?.connect().await?;
            let client = Client::from_channel(channel, support::client_settings())?;
            let first = placement(&client, bundle(&executable, "thermal", "1.0.0")?).await?;
            let installed = client.plugins.create("thermal", first, PluginValue { enabled: true }).await?.entry.unwrap();
            let installed = support::plugin_state(&client.plugins, installed, PluginState::Ready).await?;
            let recorded = run(&client).await?;
            let before = temperatures(&client, &recorded).await?;
            assert!(!before.is_empty(), "the first bundle publishes temperatures");

            // A Second Entry Cannot Take Over the Installed Plugin's Streams
            let duplicate = placement(&client, bundle(&executable, "thermal", "2.0.0")?).await?;
            let mut duplicate = client.plugins.create("thermal_copy", duplicate, PluginValue { enabled: true }).await?.entry.unwrap();
            let mut watching = client
                .plugins
                .watch_with(PluginsWatchOptions {
                    name: Some(duplicate.name.clone()),
                    ..Default::default()
                })
                .await?;
            while duplicate.failure.is_none() {
                watching.next().await?.ok_or("Await Duplicate Failure: Watch Closed")?;
                duplicate = client.plugins.get("thermal_copy").await?.entry.unwrap();
            }
            drop(watching);
            let refused = &duplicate.failure.as_ref().unwrap().message;
            assert!(refused.contains("already registered") || refused.contains("belongs to another plugin"), "{refused}");
            // Windows Holds the Refused Process's Folder Briefly After It Exits; the Delete Asks to Be Retried Until Then.
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
            loop {
                let entry = client.plugins.get("thermal_copy").await?.entry.unwrap();
                match client.plugins.delete(entry.name, entry.revision).await {
                    Ok(_) => break,
                    Err(error) if format!("{error:?}").contains("installation_in_use") && tokio::time::Instant::now() < deadline => {
                        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                    }
                    Err(error) => return Err(error.into()),
                }
            }

            // Upgrading the Installed Entry Keeps Its Streams and Recorded Evidence
            let stopped = client.plugins.set("thermal", PluginValue { enabled: false }, installed.revision).await?.entry.unwrap();
            let second = placement(&client, bundle(&executable, "thermal", "2.0.0")?).await?;
            let replaced = client.plugins.replace("thermal", second, stopped.revision).await?.entry.unwrap();
            let upgraded = client.plugins.set("thermal", PluginValue { enabled: true }, replaced.revision).await?.entry.unwrap();
            let upgraded = support::plugin_state(&client.plugins, upgraded, PluginState::Ready).await?;
            assert_eq!(upgraded.description.as_ref().unwrap().version, "2.0.0");
            assert_eq!(temperatures(&client, &recorded).await?, before, "the earlier execution stays readable");
            assert!(client.executions.get(recorded.clone()).await?.execution.is_some());

            // The Upgraded Plugin Records New Executions on the Same Streams
            let next = run(&client).await?;
            assert!(!temperatures(&client, &next).await?.is_empty(), "the upgraded bundle publishes temperatures");
            process.close().await?;
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}
