/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// An Operator Chooses, Overrides and Resets a Project

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{collections::HashMap, error::Error};

// Third Party Imports
use harmos_protocol::host::{PluginPlacement, PluginRemote, PluginState, PluginValue, plugin_placement};
use harmos_protocol::model::FileReference;
use sha2::{Digest, Sha256};
use tonic::transport::Endpoint;

// Local Imports
use super::support;
use dokime_client_internal::{Client, EvidenceSubject, EvidenceTraceabilityGetOptions};
use dokime_protocol::host::{RegisteredSelection, SelectionPlan, evidence_subject};
use dokime_protocol::model::{ArtifactScope, EvidenceScope, FileValue, Value, value};
use dokime_runtime::services;

/* === Constants === */

const SUITE: &str = "inputs.projects";
const TEMPLATE: &str = "inputs.projects.open";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

async fn download(client: &Client, file: FileReference) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut bytes = Vec::new();
    while (bytes.len() as u64) < file.length {
        let data = client.files.read(file.clone(), bytes.len() as u64, 0).await?.data;
        assert!(!data.is_empty());
        bytes.extend(data);
    }
    Ok(bytes)
}

async fn evidence(client: &Client, execution: &str, name: &str, expected: &[u8], source: &str) -> Result<FileReference, Box<dyn Error>> {
    let scope = ArtifactScope {
        execution_id: Some(execution.into()),
        ..Default::default()
    };
    let mut artifacts = HashMap::new();
    for item in client.content.artifacts.list(scope).await?.artifacts {
        let file = client.content.artifacts.get(item.artifact_id).await?.file.ok_or("Restore the Artifact")?;
        assert_eq!(download(client, file.clone()).await?, expected);
        assert!(artifacts.insert(item.filename, file).is_none());
    }
    assert_eq!(artifacts.len(), 2);
    assert!(artifacts.contains_key("observed.bin"));
    let input = artifacts.remove(&format!("Inputs/project/{name}")).ok_or("Attach the Input")?;
    let trace = client
        .evidence
        .traceability
        .get_with(EvidenceTraceabilityGetOptions {
            scope: Some(EvidenceScope {
                execution_id: Some(execution.into()),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await?;
    let inputs =
        trace.snapshots.iter().flat_map(|snapshot| &snapshot.entries).filter(|entry| entry.section == "Inputs").collect::<Vec<_>>();
    let [entry] = inputs.as_slice() else { return Err("Record One Input".into()) };
    assert_eq!(entry.section, "Inputs");
    let metadata = entry.metadata.as_ref().unwrap();
    assert_eq!(metadata.identifier, "inputs.project");
    assert_eq!(metadata.label, "Project File");
    let digest: String = Sha256::digest(expected).iter().map(|b| format!("{b:02x}")).collect();
    let text = format!("{name} · {source} · SHA-256 {digest}");
    assert_eq!(entry.value.as_ref().unwrap().kind, Some(value::Kind::Text(text)));
    Ok(input)
}

/* === Tests === */

#[test]
fn client_selects_project_files() -> Result<(), Box<dyn Error>> {
    support::run(Box::pin(async {
        tokio::time::timeout(support::SYSTEM_HANG_GUARD, async {
            let root = support::tempdir()?;
            let server = services::serve("127.0.0.1:0".parse()?, root.path(), support::settings(), support::service_settings()).await?;
            let channel = Endpoint::from_shared(format!("http://{}", server.endpoint()))?.connect().await?;
            let client = Client::from_channel(channel, support::client_settings())?;
            // A Fresh Cache Ensures the Plugin Reads Both Files Through Its Execution.
            let cache = support::tempdir()?;
            let plugin = support::PythonPlugin::fixture("inputs", Some(cache.path().to_owned())).await?;
            let placement = PluginPlacement {
                kind: Some(plugin_placement::Kind::Remote(PluginRemote { url: plugin.url.clone() })),
            };
            let entry = client.plugins.create("inputs", placement, PluginValue { enabled: true }).await?;
            support::plugin_state(&client.plugins, entry, PluginState::Ready).await?;

            // Download Before Running, Then Use the Default, an Override and the Default Again.
            let default = client.files.default(SUITE, TEMPLATE, "project").await?;
            assert_eq!(download(&client, default.clone()).await?, b"<default/>");
            assert!(client.files.delete(default.clone()).await.unwrap_err().message().contains("Retain Content"));
            let mut last = String::new();
            for override_project in [false, true, false] {
                let mut parameters = HashMap::new();
                let (reference, name, bytes, source) = if override_project {
                    let upload = support::native_file(&client, "override", "", b"<override/>").await?;
                    let file = FileValue {
                        name: "custom.xml".into(),
                        file: Some(upload.clone()),
                        sha256: vec![1],
                        ..Default::default()
                    };
                    parameters.insert("project".into(), vec![Value { kind: Some(value::Kind::File(file)) }]);
                    (upload, "custom.xml", b"<override/>".as_slice(), "Uploaded")
                } else {
                    (default.clone(), "project.xml", b"<default/>".as_slice(), "Default")
                };
                let cases = support::materialize(&client, SUITE, TEMPLATE, parameters).await?;
                last = support::admit(&client, cases).await?.remove(0);
                let mut progress = client.executions.progress.watch(last.clone()).await?;
                while !progress.next().await?.ok_or("Seal the Execution")?.sealed {}
                assert_eq!(evidence(&client, &last, name, bytes, source).await?, reference);
                assert!(client.files.delete(reference).await.unwrap_err().message().contains("Retain Content"));
            }
            let required = RegisteredSelection {
                suite_id: SUITE.into(),
                template_id: "inputs.projects.supply".into(),
                parameters: vec![],
            };
            let refused = client
                .cases
                .create(
                    SelectionPlan {
                        selections: vec![required],
                        ..Default::default()
                    },
                    true,
                )
                .await
                .unwrap_err();
            assert!(refused.message().contains("project"), "{refused}");

            // Export the Sealed Execution and Read Its Restored Evidence on Another Host.
            support::report_frozen(&client, &last).await?;
            let subject = EvidenceSubject {
                kind: Some(evidence_subject::Kind::Execution(last.clone())),
            };
            let archive = download(&client, client.evidence.archive(subject).await?.file.unwrap()).await?;
            client.executions.delete(last).await?;
            assert_eq!(download(&client, default).await?, b"<default/>");
            server.close().await?;
            plugin.close().await?;

            let other = support::tempdir()?;
            let server = services::serve("127.0.0.1:0".parse()?, other.path(), support::settings(), support::service_settings()).await?;
            let channel = Endpoint::from_shared(format!("http://{}", server.endpoint()))?.connect().await?;
            let client = Client::from_channel(channel, support::client_settings())?;
            let upload = support::native_file(&client, "archive", "", &archive).await?;
            let imported = client.executions.import(upload).await?.execution.unwrap().summary.unwrap();
            evidence(&client, &imported.execution_id, "project.xml", b"<default/>", "Default").await?;
            server.close().await?;
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}
