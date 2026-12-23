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
use dokime_client_internal::{
    Client, ContentArtifactsCreateOptions, EvidenceSubject, EvidenceTraceabilityGetOptions, ExecutionMode, ResultStatus,
};
use dokime_protocol::host::{
    ExecutionParameterSet, RegisteredSelection, RegisteredSelectionParametersEntry, SelectionPlan, SelectionValues, evidence_subject,
    execution_outcome,
};
use dokime_protocol::model::{ArtifactScope, EvidenceScope, FileSource, FileValue, Metadata, Termination, Value, origin, value};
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
        if item.filename.starts_with("Inputs/") {
            assert_eq!(
                item.content_type.as_deref(),
                Some(if source == "Default" { "application/xml" } else { "application/octet-stream" })
            );
        }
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

async fn project(client: &Client, execution: &str) -> Result<FileValue, Box<dyn Error>> {
    let mut inputs = client.executions.parameters(execution, ExecutionParameterSet::Inputs).await?.parameters;
    let Some(value::Kind::File(input)) = inputs.remove(0).value.unwrap().kind else { return Err("Return the Project File".into()) };
    Ok(input)
}

async fn queued(client: &Client, cycle: String) -> Result<String, Box<dyn Error>> {
    let mut executions = client.executions.list(cycle, Default::default(), Default::default(), Default::default()).await?.executions;
    Ok(executions.remove(0).summary.unwrap().execution_id)
}

async fn admission(client: &Client, host: &dokime_runtime::Host) -> Result<(), Box<dyn Error>> {
    let plan = |file| SelectionPlan {
        selections: vec![RegisteredSelection {
            suite_id: SUITE.into(),
            template_id: "inputs.projects.supply".into(),
            parameters: vec![RegisteredSelectionParametersEntry {
                key: "project".into(),
                value: Some(SelectionValues {
                    values: vec![Value {
                        kind: Some(value::Kind::File(FileValue {
                            name: "custom.xml".into(),
                            file: Some(file),
                            ..Default::default()
                        })),
                    }],
                }),
            }],
        }],
        ..Default::default()
    };
    let label = Metadata {
        label: "Inputs".into(),
        ..Default::default()
    };
    // Validation Does Not Retain an Upload. Forged Publication Metadata Cannot Delete It.
    let preview = support::native_file(client, "preview", "", b"preview").await?;
    client.cases.create(plan(preview.clone()), true).await?;
    let mut forged = preview.clone();
    forged.metadata.as_mut().unwrap().scope = Some("execution/other".into());
    assert!(client.files.delete(forged).await.is_err());
    client.files.delete(preview).await?;

    // A Direct Origin Cannot Skip a Required File or Invent a Default.
    let file = support::native_file(client, "queued", "", b"queued").await?;
    let origin = client.cases.create(plan(file.clone()), true).await?.cases.remove(0).origin.unwrap();
    let supplied = |source: Option<FileSource>| {
        let mut origin = origin.clone();
        let Some(origin::Kind::PluginRun(run)) = origin.kind.as_mut() else { unreachable!() };
        let parameters = &mut run.test_case.as_mut().unwrap().parameters;
        if let Some(source) = source {
            let Some(value::Kind::File(input)) = &mut parameters.get_mut("project").unwrap().kind else { unreachable!() };
            input.source = source as i32;
            input.media_type = "text/plain".into();
            input.sha256.clear();
        } else {
            parameters.clear();
        }
        origin
    };
    for invalid in [None, Some(FileSource::Default)] {
        let refused = client.cycles.create(vec![supplied(invalid)], label.clone(), false, "", "").await.unwrap_err();
        assert!(refused.message().contains("project"), "{refused}");
    }
    let cycle = client.cycles.create(vec![supplied(Some(FileSource::Uploaded))], label, false, "", "").await?.cycle.unwrap();
    let execution = queued(client, cycle.cycle_id).await?;
    assert!(client.files.delete(file.clone()).await.unwrap_err().message().contains("Retain Content"));
    let chosen = project(client, &execution).await?;
    assert_eq!(chosen.sha256, file.sha256);
    assert_eq!(chosen.media_type, "application/octet-stream");
    assert_eq!(chosen.source(), FileSource::Uploaded);

    // A Conflicting Artifact Makes Input Recording Fail Before Any Step or Cleanup Can Run.
    let scope = ArtifactScope {
        execution_id: Some(execution.clone()),
        ..Default::default()
    };
    let other = support::native_file(client, "conflict", &execution, b"other").await?;
    client
        .content
        .artifacts
        .create_with(
            other,
            "other.bin",
            "application/octet-stream",
            ContentArtifactsCreateOptions {
                scope: Some(scope.clone()),
                request_id: Some("inputs.project".into()),
                ..Default::default()
            },
        )
        .await?;
    client.executions.start(execution.clone(), ExecutionMode::Automatic, "").await?;
    let mut progress = client.executions.progress.watch(execution.clone()).await?;
    while !progress.next().await?.ok_or("Seal the Failed Execution")?.sealed {}
    let failed = host.execution(&execution)?.execution;
    assert_eq!(failed.termination, Termination::Failed as i32);
    let outcome = failed.outcome.unwrap();
    let Some(execution_outcome::Attribution::Evaluated(result)) = outcome.attribution else { panic!("Fail Input Recording") };
    assert_eq!(result.status, ResultStatus::Failed as i32);
    assert!(result.reason.contains("Record Execution Inputs"), "{result:?}");
    assert_eq!(client.content.artifacts.list(scope).await?.artifacts.len(), 1);

    // An Upload and a Default Can Share Bytes While Keeping Their Own Media Types.
    let shared = support::native_file(client, "shared", "", b"<default/>").await?;
    client.cases.create(plan(shared.clone()), false).await?;
    assert!(client.files.delete(shared.clone()).await.unwrap_err().message().contains("Retain Content"));
    assert_eq!(client.files.default(SUITE, TEMPLATE, "project").await?, shared);
    Ok(())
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
            let variable = if cfg!(windows) { "LOCALAPPDATA" } else { "XDG_CACHE_HOME" };
            let environment = [(variable.to_owned(), cache.path().display().to_string())];
            let plugin = support::PythonPlugin::fixture("inputs", &environment).await?;
            let placement = PluginPlacement {
                kind: Some(plugin_placement::Kind::Remote(PluginRemote { url: plugin.url.clone() })),
            };
            let entry = client.plugins.create("inputs", placement.clone(), PluginValue { enabled: true }).await?;
            support::plugin_state(&client.plugins, entry, PluginState::Ready).await?;

            admission(&client, server.host()).await?;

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

            let other = support::tempdir()?;
            let server = services::serve("127.0.0.1:0".parse()?, other.path(), support::settings(), support::service_settings()).await?;
            let channel = Endpoint::from_shared(format!("http://{}", server.endpoint()))?.connect().await?;
            let client = Client::from_channel(channel, support::client_settings())?;
            let upload = support::native_file(&client, "archive", "", &archive).await?;
            let imported = client.executions.import(upload).await?.execution.unwrap();
            let execution = imported.summary.unwrap().execution_id;
            let restored = evidence(&client, &execution, "project.xml", b"<default/>", "Default").await?;
            assert_eq!(project(&client, &execution).await?.file.as_ref(), Some(&restored));
            assert!(client.files.delete(restored.clone()).await.unwrap_err().message().contains("Retain Content"));
            let entry = client.plugins.create("inputs", placement, PluginValue { enabled: true }).await?;
            support::plugin_state(&client.plugins, entry, PluginState::Ready).await?;
            let rerun = client
                .cycles
                .create(
                    vec![],
                    Metadata {
                        label: "Repeat".into(),
                        ..Default::default()
                    },
                    false,
                    imported.cycle_id,
                    "  Dorothy  ",
                )
                .await?
                .cycle
                .unwrap();
            let execution = queued(&client, rerun.cycle_id).await?;
            assert_eq!(client.executions.get(execution.clone()).await?.execution.unwrap().summary.unwrap().operator, "Dorothy");
            assert_eq!(project(&client, &execution).await?.file, Some(restored));
            server.close().await?;
            plugin.close().await?;
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}
