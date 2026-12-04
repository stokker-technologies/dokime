/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Plugin Captures Device Files Into Its Executions and Matches Its Log

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;
use std::error;
use std::fs::{self, File};
use std::path::Path;
use std::time::{Duration, SystemTime};

// Third Party Imports
use dokime_protocol::host::plugin_placement;
use prost::Message;
use tonic::transport::Endpoint;

// Local Imports
use dokime::MapValue;
use dokime::RecordScope;
use dokime::Termination;
use dokime::Value;
use dokime::record_scope;
use dokime_client_internal::Client;
use dokime_client_internal::EvidenceRecordsListOptions;
use dokime_client_internal::host::PluginPlacement;
use dokime_client_internal::host::PluginRemote;
use dokime_client_internal::host::PluginValue;
use dokime_protocol::host::execution_outcome::Attribution;
use dokime_protocol::model::ArtifactScope;
use dokime_protocol::model::value;
use dokime_runtime::PluginProcess;
use dokime_runtime::services;

/* === Constants === */

const POLL: Duration = Duration::from_millis(20);

/* === Macros === */

/* === Type Aliases === */

type Artifacts = Vec<(String, Vec<u8>)>;

/* === Structs === */

#[derive(PartialEq, Message)]
struct Captured {
    #[prost(uint32, tag = "1")]
    files: u32,

    #[prost(uint64, tag = "2")]
    bytes: u64,

    #[prost(uint32, tag = "3")]
    gaps: u32,
}

#[derive(PartialEq, Message)]
struct LogMatch {
    #[prost(string, tag = "1")]
    pattern: String,

    #[prost(string, tag = "2")]
    file: String,

    #[prost(string, tag = "3")]
    line: String,

    #[prost(map = "string, string", tag = "4")]
    groups: HashMap<String, String>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

async fn run(client: &Client, template: &str, device: &Path, reports: &Path) -> Result<String, Box<dyn error::Error>> {
    let execution = admit(client, template, device, reports).await?;
    settle(client, &execution).await?;
    Ok(execution)
}

async fn admit(client: &Client, template: &str, device: &Path, reports: &Path) -> Result<String, Box<dyn error::Error>> {
    let text = |path: &Path| {
        vec![Value {
            kind: Some(value::Kind::Text(path.display().to_string())),
        }]
    };
    let parameters = HashMap::from([("root".into(), text(device)), ("reports".into(), text(reports))]);
    let cases = super::support::materialize(client, "capture.capture", template, parameters).await?;
    Ok(super::support::admit(client, cases).await?.remove(0))
}

async fn settle(client: &Client, execution: &str) -> Result<(), Box<dyn error::Error>> {
    let mut progress = client.executions.progress.watch(execution.to_owned()).await?;
    while let Some(frame) = progress.next().await? {
        if frame.sealed {
            break;
        }
    }
    let outcome = client.executions.get(execution.to_owned()).await?.execution.and_then(|execution| execution.outcome);
    match outcome.and_then(|outcome| outcome.attribution) {
        Some(Attribution::NotEvaluated(outcome)) if outcome.termination == Termination::Completed as i32 => Ok(()),
        other => Err(format!("Settle Capture Execution {execution}: Unexpected Outcome {other:?}").into()),
    }
}

async fn record<T: Message + Default>(client: &Client, execution: &str) -> Result<T, Box<dyn error::Error>> {
    let records = client
        .evidence
        .records
        .list_with(
            String::new(),
            EvidenceRecordsListOptions {
                scope: Some(RecordScope {
                    kind: Some(record_scope::Kind::Execution(execution.to_owned())),
                }),
                versions: Some(Vec::new()),
                between: Some(Default::default()),
                step: Some(String::new()),
                selection: Some(Default::default()),
                ..Default::default()
            },
        )
        .await?;
    let [record] = records.records.as_slice() else {
        return Err(format!("Read Capture Record: Expected One, Found {}", records.records.len()).into());
    };
    Ok(T::decode(record.payload.as_slice())?)
}

// Every Artifact the Execution Holds, by Name, With Its Exact Bytes; Versions of One File Share a Name.
async fn artifacts(client: &Client, execution: &str) -> Result<Artifacts, Box<dyn error::Error>> {
    let scope = ArtifactScope {
        execution_id: Some(execution.to_owned()),
        ..Default::default()
    };
    let mut contents = Vec::new();
    for artifact in client.content.artifacts.list(scope).await?.artifacts {
        let file = client.content.artifacts.get(artifact.artifact_id).await?.file.ok_or("Read Captured Artifact: Missing File")?;
        let mut bytes = Vec::new();
        while (bytes.len() as u64) < file.length {
            bytes.extend(client.files.read(file.clone(), bytes.len() as u64, 1024).await?.data);
        }
        contents.push((artifact.filename, bytes));
    }
    contents.sort();
    Ok(contents)
}

fn expected(entries: &[(&str, &[u8])]) -> Artifacts {
    entries.iter().map(|(name, bytes)| ((*name).to_owned(), bytes.to_vec())).collect()
}

/* === Tests === */

#[test]
fn plugin_captures_device_files() -> Result<(), Box<dyn error::Error>> {
    super::support::run(Box::pin(async {
        tokio::time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            // A Device Tree, and Reports Whose Newest Is b.txt
            let root = super::support::tempdir()?;
            let device = super::support::tempdir()?;
            let reports = super::support::tempdir()?;
            fs::create_dir(device.path().join("nested"))?;
            fs::write(device.path().join("device.log"), b"boot\n")?;
            fs::write(device.path().join("nested/trace.bin"), [0_u8, 1, 2])?;
            fs::write(reports.path().join("a.txt"), b"a\n")?;
            File::options().write(true).open(reports.path().join("a.txt"))?.set_modified(SystemTime::now() - Duration::from_secs(3600))?;
            fs::write(reports.path().join("b.txt"), b"b1\n")?;

            // Serve the Capture Plugin, Whose Log Observer Follows the Device
            let settings = super::support::settings();
            let server = services::serve("127.0.0.1:0".parse()?, root.path(), settings.clone(), super::support::service_settings()).await?;
            let channel = Endpoint::from_shared(format!("http://{}", server.endpoint()))?.connect().await?;
            let client = Client::from_channel(channel, super::support::client_settings())?;
            let environment = [("DOKIME_CAPTURE_DEVICE".to_owned(), device.path().display().to_string())];
            let fixture = super::support::capture_fixture()?;
            let mut plugin = PluginProcess::start_with_environment(&fixture, true, &settings.placement, &environment).await?;
            let placement = PluginPlacement {
                kind: Some(plugin_placement::Kind::Remote(PluginRemote { url: plugin.endpoint().into() })),
            };
            let created = client.plugins.create("capture", placement, PluginValue { enabled: true }).await?;
            super::support::plugin_state(&client.plugins, created.entry.unwrap(), dokime_protocol::host::PluginState::Ready).await?;
            let (device, reports) = (device.path(), reports.path());

            // Copy the Device Tree Once, Preserving Relative Paths
            let copied = run(&client, "capture.capture.copy", device, reports).await?;
            assert_eq!(record::<Captured>(&client, &copied).await?, Captured { files: 2, bytes: 8, gaps: 0 });
            assert_eq!(
                artifacts(&client, &copied).await?,
                expected(&[("device/device.log", b"boot\n"), ("device/nested/trace.bin", &[0, 1, 2])])
            );

            // Stream Only What the Device Wrote Between Start and a Later Step's Stop
            let window = run(&client, "capture.capture.window", device, reports).await?;
            assert_eq!(record::<Captured>(&client, &window).await?, Captured { files: 2, bytes: 11, gaps: 0 });
            assert_eq!(artifacts(&client, &window).await?, expected(&[("window/device.log", b"late\n"), ("window/fresh.log", b"fresh\n")]));

            // The Execution's End Stops a Stream Its Steps Left Running
            fs::remove_file(device.join("fresh.log"))?;
            let unstopped = run(&client, "capture.capture.unstopped", device, reports).await?;
            assert_eq!(
                artifacts(&client, &unstopped).await?,
                expected(&[("window/device.log", b"late\n"), ("window/fresh.log", b"fresh\n")])
            );

            // Mirror the Newest Report; the Rewrite Waits for the Initial Version, So Both Versions Stay
            let mirrored = admit(&client, "capture.capture.mirror", device, reports).await?;
            while artifacts(&client, &mirrored).await?.is_empty() {
                tokio::time::sleep(POLL).await;
            }
            let prompt = loop {
                if let Some(view) = client.prompts.list(mirrored.clone(), true).await?.prompts.first() {
                    break view.prompt.as_ref().ok_or("Read Rewrite Prompt: Missing Prompt")?.prompt_id.clone();
                }
                tokio::time::sleep(POLL).await;
            };
            client.prompts.answers.create(prompt, "0", MapValue::default(), true).await?;
            settle(&client, &mirrored).await?;
            assert_eq!(record::<Captured>(&client, &mirrored).await?, Captured { files: 2, bytes: 7, gaps: 0 });
            assert_eq!(artifacts(&client, &mirrored).await?, expected(&[("mirror/b.txt", b"b1\n"), ("mirror/b.txt", b"b22\n")]));

            // The Log Observer Records Only the Error the Device Wrote While It Sampled
            let watched = run(&client, "capture.capture.watch", device, reports).await?;
            let matched = LogMatch {
                pattern: "error".into(),
                file: "device.log".into(),
                line: "ERROR 42".into(),
                groups: HashMap::from([("code".into(), "42".into())]),
            };
            assert_eq!(record::<LogMatch>(&client, &watched).await?, matched);

            server.close().await?;
            plugin.close().await?;
            Ok::<(), Box<dyn error::Error>>(())
        })
        .await?
    }))
}
