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
use harmos_protocol::host::plugin_placement;
use prost::Message;
use tonic::transport::Endpoint;

// Local Imports
use dokime::CapturedRecordSelection;
use dokime::EvidenceScope;
use dokime::MapValue;
use dokime::Termination;
use dokime::Value;
use dokime_client_internal::Client;
use dokime_client_internal::EvidenceRecordsListOptions;
use dokime_client_internal::PromptsListOptions;
use dokime_protocol::host::PromptInstance;
use dokime_protocol::host::evidence::AnnotationOwner;
use dokime_protocol::host::evidence::AnnotationOwnerOwner;
use dokime_protocol::host::evidence::AnnotationSelection;
use dokime_protocol::host::evidence::ExecutionNoteOwner;
use dokime_protocol::host::evidence::annotation_owner_owner;
use dokime_protocol::host::execution_outcome::Attribution;
use dokime_protocol::model::ArtifactScope;
use dokime_protocol::model::value;
use dokime_runtime::PluginProcess;
use dokime_runtime::services;
use dokime_storage::CONTENT_CHUNK_BYTES;
use harmos_protocol::host::PluginPlacement;
use harmos_protocol::host::PluginRemote;
use harmos_protocol::host::PluginValue;

/* === Constants === */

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

#[derive(PartialEq, Message)]
struct Inspected {
    #[prost(string, tag = "1")]
    note: String,

    #[prost(double, optional, tag = "2")]
    supply: Option<f64>,

    #[prost(bool, tag = "3")]
    passed: bool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/// Run One Template, Answering Every Form Its Steps Open, and Return Its Completed Execution.
async fn run(client: &Client, suite: &str, template: &str, device: &Path, reports: &Path) -> Result<String, Box<dyn error::Error>> {
    let text = |path: &Path| {
        vec![Value {
            kind: Some(value::Kind::Text(path.display().to_string())),
        }]
    };
    let parameters = HashMap::from([("root".into(), text(device)), ("reports".into(), text(reports))]);
    let cases = super::support::materialize(client, suite, &format!("{suite}.{template}"), parameters).await?;
    let execution = super::support::admit(client, cases).await?.remove(0);
    let mut progress = client.executions.progress.watch(execution.clone()).await?;
    while let Some(frame) = progress.next().await? {
        if frame.sealed {
            break;
        }
        if frame.phase == "prompt" {
            let kind = |kind| Value { kind: Some(kind) };
            let values = HashMap::from([
                ("supply".to_owned(), kind(value::Kind::Number(12.5))),
                ("passed".to_owned(), kind(value::Kind::Boolean(true))),
            ]);
            for prompt in prompts(client, &execution, true).await? {
                client.prompts.answers.create(prompt.prompt_id, "", MapValue { values: values.clone() }, true).await?;
            }
        }
    }
    let outcome = client.executions.get(execution.clone()).await?.execution.and_then(|execution| execution.outcome);
    match outcome.and_then(|outcome| outcome.attribution) {
        Some(Attribution::NotEvaluated(outcome)) if outcome.termination == Termination::Completed as i32 => Ok(execution),
        other => Err(format!("Run Capture Template {template}: Unexpected Outcome {other:?}").into()),
    }
}

async fn prompts(client: &Client, execution: &str, pending: bool) -> Result<Vec<PromptInstance>, Box<dyn error::Error>> {
    let options = PromptsListOptions {
        execution_id: Some(execution.to_owned()),
        ..Default::default()
    };
    Ok(client.prompts.list_with(String::new(), pending, options).await?.prompts.into_iter().filter_map(|view| view.prompt).collect())
}

/// The One Record of a Type the Execution Holds, Whose Identifier Follows the Plugin's.
async fn record<T: Message + Default>(client: &Client, execution: &str, kind: &str) -> Result<T, Box<dyn error::Error>> {
    let records = client
        .evidence
        .records
        .list_with(
            String::new(),
            EvidenceRecordsListOptions {
                selection: Some(CapturedRecordSelection {
                    scope: Some(EvidenceScope {
                        execution_id: Some(execution.to_owned()),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                versions: Some(Vec::new()),
                between: Some(Default::default()),
                ..Default::default()
            },
        )
        .await?;
    let written = records.records.iter().filter(|record| record.record_type.ends_with(kind)).collect::<Vec<_>>();
    let [record] = written.as_slice() else {
        return Err(format!("Read Record {kind}: Expected One, Found {}", written.len()).into());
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
            bytes.extend(client.files.read(file.clone(), bytes.len() as u64, CONTENT_CHUNK_BYTES as u64).await?.data);
        }
        contents.push((artifact.filename, bytes));
    }
    contents.sort();
    Ok(contents)
}

fn expected(entries: &[(&str, &[u8])]) -> Artifacts {
    entries.iter().map(|(name, bytes)| ((*name).to_owned(), bytes.to_vec())).collect()
}

/// Every Language's Plugin Declares the Same Templates, So One Table of Results Holds for All of Them.
fn captures(language: &'static str) -> Result<(), Box<dyn error::Error>> {
    super::support::run(Box::pin(async move {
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

            // Serve the Plugin, Whose Observers Follow the Device
            let settings = super::support::settings();
            let server = services::serve("127.0.0.1:0".parse()?, root.path(), settings.clone(), super::support::service_settings()).await?;
            let channel = Endpoint::from_shared(format!("http://{}", server.endpoint()))?.connect().await?;
            let client = Client::from_channel(channel, super::support::client_settings())?;
            let environment = [("DOKIME_CAPTURE_DEVICE".to_owned(), device.path().display().to_string())];
            // C# and C++ Declare the Suite in Their One Compiled Test Plugin
            let name = if matches!(language, "csharp" | "cpp") { "thermal" } else { "capture" };
            let (mut native, mut python) = (None, None);
            let url = if language == "python" {
                python.insert(super::support::PythonPlugin::fixture("capture", &environment).await?).url.clone()
            } else {
                let fixture =
                    if language == "rust" { super::support::capture_fixture() } else { super::support::language_fixture(language) }?;
                let plugin = PluginProcess::start_with_environment(&fixture, true, &settings.placement, &environment).await?;
                native.insert(plugin).endpoint().to_owned()
            };
            let placement = PluginPlacement {
                kind: Some(plugin_placement::Kind::Remote(PluginRemote { url })),
            };
            let created = client.plugins.create(name, placement, PluginValue { enabled: true }).await?;
            super::support::plugin_state(&client.plugins, created, harmos_protocol::host::PluginState::Ready).await?;
            let suite = format!("{name}.capture");
            let (device, reports) = (device.path(), reports.path());
            let run = async |template: &str| run(&client, &suite, template, device, reports).await;

            // Copy the Device Tree Once, Preserving Relative Paths
            let copied = run("copy").await?;
            assert_eq!(record::<Captured>(&client, &copied, ".captured").await?, Captured { files: 2, bytes: 8, gaps: 0 });
            assert_eq!(
                artifacts(&client, &copied).await?,
                expected(&[("device/device.log", b"boot\n"), ("device/nested/trace.bin", &[0, 1, 2])])
            );

            // Stream Only What the Device Wrote Between Start and a Later Step's Stop
            let window = run("window").await?;
            assert_eq!(record::<Captured>(&client, &window, ".captured").await?, Captured { files: 2, bytes: 11, gaps: 0 });
            assert_eq!(artifacts(&client, &window).await?, expected(&[("window/device.log", b"late\n"), ("window/fresh.log", b"fresh\n")]));

            // Mirror the Newest Report; the Rewritten File Keeps One Artifact Holding Its Latest Version
            let mirrored = run("mirror").await?;
            assert_eq!(record::<Captured>(&client, &mirrored, ".captured").await?, Captured { files: 1, bytes: 4, gaps: 0 });
            assert_eq!(artifacts(&client, &mirrored).await?, expected(&[("mirror/b.txt", b"b22\n")]));

            // The Log Observer Records Only the Error the Device Wrote While It Sampled, and the Step Ends Once the Trace Has Grown
            let watched = run("watch").await?;
            let matched = LogMatch {
                pattern: "error".into(),
                file: "device.log".into(),
                line: "ERROR 42".into(),
                groups: HashMap::from([("code".into(), "42".into())]),
            };
            assert_eq!(record::<LogMatch>(&client, &watched, ".match").await?, matched);

            // A Form Opens With the Step's Values and Returns the Operator's; the Note and the Captioned File Stay With the Run
            let inspected = run("inspect").await?;
            let asked = prompts(&client, &inspected, false).await?.remove(0).definition.ok_or("Read Prompt: Missing Definition")?;
            assert_eq!(asked.metadata.unwrap_or_default().label, "Charger Inspection");
            assert_eq!(asked.message, "Look at the Indicator");
            let fields = asked.fields.iter().map(|field| {
                let metadata = field.metadata.clone().unwrap_or_default();
                (metadata.identifier, metadata.label, field.unit.as_str(), field.required, field.min)
            });
            let declared = [
                ("note", "Note", "", true, None),
                ("supply", "Supply Voltage", "V", true, Some(0.0)),
                ("passed", "Passed", "", true, None),
            ];
            assert_eq!(
                fields.collect::<Vec<_>>(),
                declared.map(|(id, label, unit, required, min)| (id.into(), label.into(), unit, required, min))
            );
            let written = Inspected {
                note: "Cable 2".into(),
                supply: Some(12.5),
                passed: true,
            };
            assert_eq!(record::<Inspected>(&client, &inspected, ".inspected").await?, written);
            assert_eq!(artifacts(&client, &inspected).await?, expected(&[("scope/burst.txt", b"burst\n")]));
            let scope = ArtifactScope {
                execution_id: Some(inspected.clone()),
                ..Default::default()
            };
            let attached = client.content.artifacts.list(scope).await?.artifacts.remove(0);
            assert_eq!((attached.caption.as_str(), attached.content_type.as_deref()), ("Load Step at 5 A", Some("text/plain")));
            let cycle = client.executions.get(inspected.clone()).await?.execution.ok_or("Read Execution: Missing Detail")?.cycle_id;
            let owner = annotation_owner_owner::Kind::Execution(ExecutionNoteOwner { cycle_id: cycle, execution_id: inspected });
            let selection = AnnotationSelection {
                owner: Some(AnnotationOwner {
                    owner: Some(AnnotationOwnerOwner { kind: Some(owner) }),
                }),
                ..Default::default()
            };
            let notes = client.evidence.notes.list(selection).await?.notes;
            let notes = notes.iter().map(|note| (note.author.as_deref(), note.message.as_str())).collect::<Vec<_>>();
            assert_eq!(notes, [(Some(name), "Cable 2 Inspected")]);

            // What the Host Alone Decides Runs Once, With the Rust Plugin
            if language == "rust" {
                // The Execution's End Stops a Stream Its Steps Left Running
                fs::remove_file(device.join("fresh.log"))?;
                let unstopped = run("unstopped").await?;
                assert_eq!(
                    artifacts(&client, &unstopped).await?,
                    expected(&[("window/device.log", b"late\n"), ("window/fresh.log", b"fresh\n")])
                );

                // A Host Built Without the Library's `ssh` Feature Refuses an SSH Source, Naming the Feature
                let refused = run("ssh").await.expect_err("Refuse an SSH Source").to_string();
                assert!(refused.contains("Read SSH Sources: Build the Host With the `ssh` Feature"), "{refused}");
            }

            server.close().await?;
            if let Some(mut plugin) = native {
                plugin.close().await?;
            }
            if let Some(plugin) = python {
                plugin.close().await?;
            }
            Ok::<(), Box<dyn error::Error>>(())
        })
        .await?
    }))
}

/* === Tests === */

#[test]
fn rust_plugin_captures_device_files() -> Result<(), Box<dyn error::Error>> {
    captures("rust")
}

#[test]
fn python_plugin_captures_device_files() -> Result<(), Box<dyn error::Error>> {
    captures("python")
}

#[test]
fn csharp_plugin_captures_device_files() -> Result<(), Box<dyn error::Error>> {
    captures("csharp")
}

#[test]
fn cpp_plugin_captures_device_files() -> Result<(), Box<dyn error::Error>> {
    captures("cpp")
}
