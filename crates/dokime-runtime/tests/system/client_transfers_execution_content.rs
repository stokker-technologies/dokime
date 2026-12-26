/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Client Transfers Execution Content

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;
use std::error::Error;
use std::io::{Cursor, Read};

// Third Party Imports
use harmos_protocol::host::{PluginState, plugin_placement};
use harmos_protocol::model::FileMetadata;
use harmos_protocol::model::FileReference;
use harmos_protocol::model::PageRequest;
use prost::Message;
use sha2::Digest;
use sha2::Sha256;
use tokio::time;
use tonic::Code;
use tonic::transport::Endpoint;
use zip::ZipArchive;

// Local Imports
use super::client_runs_thermal_suite_over_grpc::HostProcess;
use dokime::ArtifactScope;
use dokime::MapValue;
use dokime_client_internal::Client;
use dokime_client_internal::ContentArtifactsCreateOptions;
use dokime_client_internal::ContentArtifactsListOptions;
use dokime_client_internal::ContentArtifactsMoveOptions;
use dokime_client_internal::EvidenceSubject;
use dokime_client_internal::FilesDeleteOptions;
use dokime_client_internal::FilesReadOptions;
use dokime_client_internal::FilesUploadsAppendOptions;
use dokime_client_internal::FilesUploadsCreateOptions;
use dokime_client_internal::FilesUploadsPublishOptions;
use dokime_client_internal::FilesUploadsResumeOptions;
use dokime_client_internal::FilesWatchOptions;
use dokime_protocol::host::content::ArtifactsCreateRequest;
use dokime_protocol::host::evidence_subject;
use dokime_protocol::model::ArtifactMetadata;
use dokime_runtime::Host;
use dokime_runtime::PluginProcess;
use dokime_storage::CONTENT_CHUNK_BYTES;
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

/// One Execution's Evidence Archive, Read Through the Native File Resource.
async fn export(client: &Client, execution: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let subject = EvidenceSubject {
        kind: Some(evidence_subject::Kind::Execution(execution.into())),
    };
    let archived = client.evidence.archive(subject).await?.file.unwrap();
    let mut bytes = Vec::new();
    while bytes.len() < archived.length as usize {
        let page = client.files.read(archived.clone(), bytes.len() as u64, CONTENT_CHUNK_BYTES as u64).await?;
        assert!(!page.data.is_empty());
        bytes.extend(page.data);
    }
    assert_eq!(Sha256::digest(&bytes).as_slice(), archived.sha256);
    Ok(bytes)
}

/* === Tests === */

#[test]
fn native_archive_preserves_file_bytes_and_history() -> Result<(), Box<dyn Error>> {
    super::support::run(Box::pin(async {
        time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            // Create Product Evidence and Publish Its File Through the Registered Backend
            let root = super::support::tempdir()?;
            let host = Host::open(root.path(), super::support::settings(), super::support::service_settings()).await?;
            let entry = host.add_managed("content", &super::support::content_fixture()?, &[]).await?;
            let origin = host.materialize(&entry, "content.capture", HashMap::new()).await?;
            let cycle = host.start_cycle(vec![origin], "").await?;
            let execution = cycle.executions[0].clone();
            cycle.wait().await?;
            host.shutdown().await?;
            drop(host);
            let process = HostProcess::start(root.path()).await?;
            let channel = Endpoint::from_shared(process.url.clone())?.connect().await?;
            let client = Client::from_channel(channel.clone(), super::support::client_settings())?;
            let scope = ArtifactScope {
                execution_id: Some(execution.clone()),
                ..Default::default()
            };
            let artifact = client.content.artifacts.list(scope).await?.artifacts.remove(0);
            let reference = client.content.artifacts.get(artifact.artifact_id.clone()).await?.file.unwrap();
            let bytes = b"replacement\n".to_vec();

            // Read the Archive Through the Same Native File Resource
            let bytes_out = export(&client, &execution).await?;
            let mut archive = ZipArchive::new(Cursor::new(bytes_out.clone()))?;
            // Each File Sits Under Its Output Path, and the Catalog Lists It Once With Its Native Reference
            let (_directory, catalog) = super::support::catalog(&bytes_out)?;
            let mut query =
                catalog.prepare("SELECT path,role,size,sha256,reference,artifact FROM files WHERE role IN ('artifact','file')")?;
            let listed = query
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, Vec<u8>>(3)?,
                        row.get::<_, Vec<u8>>(4)?,
                        row.get::<_, Option<Vec<u8>>>(5)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut retained_content = 0;
            for (path, role, size, sha256, embedded, stored) in listed {
                assert!(["artifacts/", "media/"].iter().any(|directory| path.starts_with(directory)));
                let mut original = Vec::new();
                archive.by_name(&path)?.read_to_end(&mut original)?;
                let embedded = FileReference::decode(embedded.as_slice())?;
                assert_eq!(embedded.metadata.as_ref().unwrap().scope.as_deref(), Some(format!("execution/{execution}").as_str()));
                assert_eq!((embedded.length, size as usize), (original.len() as u64, original.len()));
                assert_eq!(sha256, Sha256::digest(&original).to_vec());
                if let Some(stored) = stored {
                    let stored = dokime_storage::StoredArtifact::decode(stored.as_slice())?;
                    assert_eq!(role, "artifact");
                    assert_eq!(stored.artifact.as_ref().unwrap().artifact_id, artifact.artifact_id);
                    assert!(path.ends_with(&format!("/{}", artifact.filename)));
                    assert_eq!(embedded.metadata.as_ref().unwrap().id, reference.metadata.as_ref().unwrap().id);
                    assert_eq!(original, bytes);
                    retained_content += 1;
                }
            }
            assert!(archive.file_names().filter_map(Result::ok).all(|member| !member.ends_with(".pb") && !member.ends_with(".json")));
            assert_eq!(retained_content, 1);
            drop(query);

            // Deleting the Sealed Execution Removes the Files It Owns
            assert_eq!(client.files.read(reference.clone(), 0, 64).await?.data, b"replacement\n");
            client.executions.delete(execution.clone()).await?;
            assert!(client.files.read(reference, 0, 64).await.is_err());

            // Importing the Archive Restores the Sealed Execution With Its Artifact and File Bytes
            let uploaded = super::support::native_file(&client, "imported-archive", "", &bytes_out).await?;
            let imported = client.executions.import(uploaded).await?.execution.unwrap();
            assert_eq!(imported.summary.unwrap().execution_id, execution);
            assert!(imported.provenance.is_some());
            let scope = ArtifactScope {
                execution_id: Some(execution.clone()),
                ..Default::default()
            };
            let restored = client.content.artifacts.list(scope).await?.artifacts.remove(0);
            assert_eq!(
                (restored.artifact_id.as_str(), restored.filename.as_str()),
                (artifact.artifact_id.as_str(), artifact.filename.as_str())
            );
            let file = client.content.artifacts.get(restored.artifact_id).await?.file.unwrap();
            assert_eq!(client.files.read(file, 0, 64).await?.data, b"replacement\n");

            // Exporting the Imported Copy States the Same Outcome, Parameters and Criteria
            let result =
                |catalog: &rusqlite::Connection| catalog.query_row("SELECT result FROM executions", [], |row| row.get::<_, Vec<u8>>(0));
            let (_again, copied) = super::support::catalog(&export(&client, &execution).await?)?;
            assert_eq!(result(&copied)?, result(&catalog)?);
            process.close().await?;
            Ok::<_, Box<dyn Error>>(())
        })
        .await?
    }))
}

#[test]
fn client_transfers_execution_content() -> Result<(), Box<dyn Error>> {
    super::support::run(Box::pin(async {
        time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            // Prepare Registered Files and an Independent Execution
            let root = super::support::tempdir()?;
            // Admit Two Plugin Runs and Keep Their Operator Prompts Open
            let mut plugin = PluginProcess::start(&super::support::content_fixture()?, true, &super::support::settings().placement).await?;
            let process = HostProcess::start(root.path()).await?;
            let channel = Endpoint::from_shared(process.url.clone())?.connect().await?;
            let client = Client::from_channel(channel.clone(), super::support::client_settings())?;
            let entry = client
                .plugins
                .create(
                    "content",
                    PluginPlacement {
                        kind: Some(plugin_placement::Kind::Remote(PluginRemote { url: plugin.endpoint().into() })),
                    },
                    PluginValue { enabled: true },
                )
                .await?;
            super::support::plugin_state(&client.plugins, entry, PluginState::Ready).await?;
            let cases = super::support::materialize(&client, "content", "content.progress", HashMap::new()).await?;
            let executions = super::support::admit(&client, vec![cases[0].clone(), cases[0].clone()]).await?;
            let execution = executions[0].clone();
            let other = executions[1].clone();
            let cycle = client.executions.get(execution.clone()).await?.execution.unwrap().cycle_id;
            for id in &executions {
                let mut progress = client.executions.progress.watch(id.clone()).await?;
                while let Some(frame) = progress.next().await? {
                    if frame.phase == "prompt" {
                        break;
                    }
                }
            }
            let bytes = vec![42; 140003];
            let reference = super::support::native_file(&client, "uploaded", &execution, &bytes).await?;
            let uploaded = client
                .content
                .artifacts
                .create_with(
                    reference,
                    "capture.bin",
                    "application/octet-stream",
                    ContentArtifactsCreateOptions {
                        scope: Some(ArtifactScope {
                            execution_id: Some(execution.clone()),
                            cycle_id: Some(cycle.clone()),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                )
                .await?
                .artifact
                .unwrap();
            let artifacts = Client::from_channel(channel.clone(), super::support::client_settings())?.content.artifacts.clone();
            let first = artifacts
                .list_with(
                    Default::default(),
                    ContentArtifactsListOptions {
                        page: Some(PageRequest { page_size: 1, ..Default::default() }),
                        ..Default::default()
                    },
                )
                .await?;
            assert_eq!(first.artifacts.len(), 1);
            let uploaded = artifacts.get(uploaded.artifact_id).await?;
            let reference = uploaded.file.unwrap();
            assert_eq!(reference.length, bytes.len() as u64);
            assert_eq!(reference.sha256, Sha256::digest(&bytes).as_slice());
            let request = ArtifactsCreateRequest {
                file: Some(reference.clone()),
                scope: Some(ArtifactScope {
                    execution_id: Some(execution.clone()),
                    cycle_id: Some(cycle.clone()),
                    ..Default::default()
                }),
                filename: "attached.bin".into(),
                content_type: "application/octet-stream".into(),
                request_id: "attach".into(),
                caption: Some("Load Step at 5 A".into()),
            };
            let attached = artifacts
                .create_with(
                    ((request.clone()).file).unwrap_or_default(),
                    (request.clone()).filename,
                    (request.clone()).content_type,
                    ContentArtifactsCreateOptions {
                        scope: Some(((request.clone()).scope).unwrap_or_default()),
                        request_id: Some((request.clone()).request_id),
                        caption: request.caption.clone(),
                        ..Default::default()
                    },
                )
                .await?;
            assert_eq!(
                artifacts
                    .create_with(
                        ((request.clone()).file).unwrap_or_default(),
                        (request.clone()).filename,
                        (request.clone()).content_type,
                        ContentArtifactsCreateOptions {
                            scope: Some(((request.clone()).scope).unwrap_or_default()),
                            request_id: Some((request.clone()).request_id),
                            caption: request.caption.clone(),
                            ..Default::default()
                        }
                    )
                    .await?,
                attached
            );
            let mut changed = request.clone();
            changed.filename = "changed.bin".into();
            assert!(
                artifacts
                    .create_with(
                        changed.file.unwrap(),
                        changed.filename,
                        changed.content_type,
                        ContentArtifactsCreateOptions {
                            scope: Some(changed.scope.unwrap()),
                            request_id: Some(changed.request_id),
                            caption: changed.caption,
                            ..Default::default()
                        }
                    )
                    .await
                    .is_err()
            );
            let mut foreign = request.clone();
            foreign.scope.as_mut().unwrap().execution_id = Some(other.clone());
            assert!(
                artifacts
                    .create_with(
                        ((foreign.clone()).file).unwrap_or_default(),
                        (foreign.clone()).filename,
                        (foreign.clone()).content_type,
                        ContentArtifactsCreateOptions {
                            scope: Some(((foreign.clone()).scope).unwrap_or_default()),
                            request_id: Some((foreign.clone()).request_id),
                            caption: foreign.caption.clone(),
                            ..Default::default()
                        }
                    )
                    .await
                    .is_err()
            );
            let committed = attached.clone();
            let attached = attached.artifact.unwrap();
            assert_eq!(attached.caption, "Load Step at 5 A");
            let stored = artifacts.get(attached.artifact_id.clone()).await?.file.unwrap();
            assert_eq!(stored.length, bytes.len() as u64);
            let mut actual = Vec::new();
            while actual.len() < bytes.len() {
                actual.extend(client.files.read(stored.clone(), actual.len() as u64, CONTENT_CHUNK_BYTES as u64).await?.data);
            }
            assert_eq!(actual, bytes);
            // Move It Into a Folder: Its File Stays, and Neither Its Creation Nor the Move Runs Twice
            let id = attached.artifact_id.clone();
            let once = || ContentArtifactsMoveOptions {
                request_id: Some("move".into()),
                ..Default::default()
            };
            let moved = artifacts.move_with(id.clone(), "logs/attached.bin", once()).await?.artifact.unwrap();
            assert_eq!(
                moved,
                ArtifactMetadata {
                    filename: "logs/attached.bin".into(),
                    ..attached
                }
            );
            assert_eq!(artifacts.move_with(id.clone(), "logs/attached.bin", once()).await?.artifact.as_ref(), Some(&moved));
            let replay = || ContentArtifactsCreateOptions {
                scope: request.scope.clone(),
                request_id: Some(request.request_id.clone()),
                caption: request.caption.clone(),
                ..Default::default()
            };
            let file = request.file.clone().unwrap();
            assert_eq!(artifacts.create_with(file, "attached.bin", "application/octet-stream", replay()).await?, committed);
            let listed = artifacts.list(request.scope.clone().unwrap()).await?.artifacts;
            assert_eq!(listed.iter().filter(|artifact| artifact.artifact_id == id).collect::<Vec<_>>(), [&moved]);
            assert_eq!(artifacts.get(id.clone()).await?.file, Some(stored));
            // Refuse Another Artifact's Path and a Path That Leaves Its Folder
            for path in ["capture.bin", "Capture.bin", "capture.bin/attached.bin"] {
                assert_eq!(artifacts.r#move(id.clone(), path).await.unwrap_err().code(), Code::Aborted, "{path}");
            }
            for path in ["", "../attached.bin", "logs//attached.bin", "logs\\attached.bin", "AUX/attached.bin", "Failed?/attached.bin"] {
                assert_eq!(artifacts.r#move(id.clone(), path).await.unwrap_err().code(), Code::InvalidArgument, "{path}");
            }
            // Seal Both Runs Before Verifying Retained Evidence Across Restart.
            for id in &executions {
                let mut progress = client.executions.progress.watch(id.clone()).await?;
                let pending = client.prompts.list(id.clone(), true).await?;
                let prompt = pending.prompts[0].prompt.as_ref().unwrap().prompt_id.clone();
                client.prompts.answers.create(prompt, "Continue", MapValue::default(), true).await?;
                while progress.next().await?.is_some() {}
            }

            // A Sealed Run Keeps Every Artifact in Its Place
            assert_eq!(artifacts.r#move(id.clone(), "attached.bin").await.unwrap_err().code(), Code::FailedPrecondition);
            let evidence =
                Client::from_channel(Endpoint::from_shared(process.url.clone())?.connect().await?, super::support::client_settings())?
                    .evidence
                    .clone();
            let archived = evidence
                .archive(EvidenceSubject {
                    kind: Some(evidence_subject::Kind::Execution(execution.clone())),
                })
                .await?;
            assert!(archived.file.unwrap().length > bytes.len() as u64);
            process.close().await?;
            let process = HostProcess::start(root.path()).await?;
            let artifacts =
                Client::from_channel(Endpoint::from_shared(process.url.clone())?.connect().await?, super::support::client_settings())?
                    .content
                    .artifacts
                    .clone();
            let replay = artifacts
                .create_with(
                    request.file.clone().unwrap(),
                    request.filename.clone(),
                    request.content_type.clone(),
                    ContentArtifactsCreateOptions {
                        scope: Some(request.scope.clone().unwrap()),
                        request_id: Some(request.request_id.clone()),
                        caption: request.caption.clone(),
                        ..Default::default()
                    },
                )
                .await?;
            assert_eq!(replay, committed);
            let restored = artifacts.get(id).await?;
            assert_eq!(restored.metadata, Some(moved));
            assert_eq!(restored.file.unwrap().sha256, reference.sha256);
            process.close().await?;
            plugin.close().await?;
            Ok::<_, Box<dyn Error>>(())
        })
        .await?
    }))
}

#[test]
fn native_file_upload_recovery_preserves_history() -> Result<(), Box<dyn Error>> {
    super::support::run(Box::pin(async {
        time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            // Exercise Native File Production Independently of Execution Evidence Admission.
            let root = super::support::tempdir()?;
            let process = HostProcess::start(root.path()).await?;
            let bytes = vec![42; 140003];
            // Replay Upload Creation and a Lost Chunk Reply Without Appending Twice
            let channel = Endpoint::from_shared(process.url.clone())?.connect().await?;
            let client = Client::from_channel(channel.clone(), super::support::client_settings())?;
            let metadata = FileMetadata {
                scope: None,
                media_type: "application/octet-stream".into(),
                expected_length: Some(bytes.len() as u64),
                ..Default::default()
            };
            let options = FilesUploadsCreateOptions {
                request_id: Some("resumable-file".into()),
                ..Default::default()
            };
            let mut invalid = metadata.clone();
            invalid.scope = Some("invalid-scope".into());
            assert!(client.files.uploads.create(invalid).await.is_err());
            let created = client
                .files
                .uploads
                .create_with(
                    metadata.clone(),
                    FilesUploadsCreateOptions {
                        request_id: options.request_id.clone(),
                        ..Default::default()
                    },
                )
                .await?;
            assert_eq!(client.files.uploads.create_with(metadata, options).await?, created);
            let original = created.upload.unwrap();
            let expected_scope = Some(format!("root/{}", original.history.as_ref().unwrap().store));
            let split = bytes.len().min(created.chunk_bytes as usize).min(17);
            let first_bytes = bytes[..split].to_vec();
            let options = FilesUploadsAppendOptions {
                request_id: Some("first-chunk".into()),
                ..Default::default()
            };
            let first = client
                .files
                .uploads
                .append_with(
                    original.clone(),
                    0,
                    first_bytes.clone(),
                    FilesUploadsAppendOptions {
                        request_id: options.request_id.clone(),
                        ..Default::default()
                    },
                )
                .await?;
            assert_eq!(client.files.uploads.append_with(original.clone(), 0, first_bytes.clone(), options).await?, first);
            let mut changed = first_bytes;
            changed[0] ^= 1;
            let options = FilesUploadsAppendOptions {
                request_id: Some("first-chunk".into()),
                ..Default::default()
            };
            assert!(client.files.uploads.append_with(original.clone(), 0, changed, options).await.is_err());
            let progress = client.files.uploads.get(original.clone()).await?.upload.unwrap();
            assert_eq!(progress.accepted_length, split as u64);
            assert!(first.receipt.as_ref().unwrap().durable_at.is_none());
            // Await Graceful Settlement Before Verifying the Durable Prefix After Restart
            process.close().await?;

            // Reopen the Backend, Resume the Upload and Fence Its Previous Writer
            let process = HostProcess::start(root.path()).await?;
            let channel = Endpoint::from_shared(process.url.clone())?.connect().await?;
            let client = Client::from_channel(channel.clone(), super::support::client_settings())?;
            let uploads = client.files.uploads.clone();
            let file_client = client.files.clone();
            let retained = uploads.get(original.clone()).await?.upload.unwrap();
            assert_eq!(retained.durable_length, split as u64);
            let resumed = uploads
                .resume_with(
                    original.clone(),
                    FilesUploadsResumeOptions {
                        request_id: Some("resume-file".into()),
                        ..Default::default()
                    },
                )
                .await?;
            let upload = resumed.upload.unwrap();
            assert_ne!(upload.writer_generation, original.writer_generation);
            assert!(uploads.append(original, split as u64, vec![1]).await.is_err());
            let mut offset = split;
            while offset < bytes.len() {
                let end = bytes.len().min(offset + resumed.chunk_bytes as usize);
                let options = FilesUploadsAppendOptions {
                    request_id: Some(format!("remaining-{offset}")),
                    ..Default::default()
                };
                uploads.append_with(upload.clone(), offset as u64, bytes[offset..end].to_vec(), options).await?;
                offset = end;
            }
            let options = FilesUploadsPublishOptions {
                request_id: Some("publish-file".into()),
                ..Default::default()
            };
            let digest = Sha256::digest(&bytes).to_vec();
            let published = uploads
                .publish_with(
                    upload.clone(),
                    bytes.len() as u64,
                    digest.clone(),
                    FilesUploadsPublishOptions {
                        request_id: options.request_id.clone(),
                        ..Default::default()
                    },
                )
                .await?;
            assert_eq!(uploads.publish_with(upload, bytes.len() as u64, digest, options).await?, published);
            let selected = file_client.get(published.upload.unwrap()).await?;
            let reference = selected.file.clone().unwrap();
            assert_eq!(reference.metadata.as_ref().unwrap().scope, expected_scope);
            let mut read = Vec::new();
            while read.len() < bytes.len() {
                let options = FilesReadOptions {
                    at: selected.resolved_at.clone(),
                    ..Default::default()
                };
                let page = file_client.read_with(reference.clone(), read.len() as u64, selected.chunk_bytes, options).await?;
                assert_eq!(page.resolved_at, selected.resolved_at);
                assert!(!page.data.is_empty());
                read.extend(page.data);
            }
            assert_eq!(read, bytes);

            // Watch Immutable Published Content in Order Through Its Final Completion
            let mut watch = file_client
                .watch_with(
                    0,
                    FilesWatchOptions {
                        file: Some(reference.clone()),
                        ..Default::default()
                    },
                )
                .await?;
            let mut followed = Vec::new();
            let mut completed = false;
            while let Some(frame) = watch.next().await? {
                if let Some(data) = frame.data {
                    assert_eq!(data.offset, followed.len() as u64);
                    followed.extend(data.bytes);
                }
                if let Some(completion) = frame.completion {
                    assert_eq!(completion.bytes, followed.len() as u64);
                    completed = true;
                }
            }
            assert!(completed);
            assert_eq!(followed, bytes);

            // Only the Original Reference Can Replay the Delete After Its Bytes Are Gone.
            let options = FilesDeleteOptions {
                request_id: Some("delete-file".into()),
                ..Default::default()
            };
            let receipt = file_client.delete_with(reference.clone(), options.clone()).await?;
            assert!(receipt.completed);
            assert!(file_client.get(reference.clone()).await.is_err());
            let mut forged = reference.clone();
            forged.sha256[0] ^= 1;
            assert!(file_client.delete_with(forged, options.clone()).await.is_err());
            assert_eq!(file_client.delete_with(reference, options).await?, receipt);
            process.close().await?;
            Ok::<_, Box<dyn Error>>(())
        })
        .await?
    }))
}
