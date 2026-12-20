/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Cycle Seal Finality and Retention

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    collections::HashMap,
    error::Error,
    fs,
    io::{Cursor, Read},
};

// Third Party Imports
use harmos_protocol::host::{PluginState, plugin_placement};
use harmos_protocol::model::FileMetadata;
use prost::Message;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use tonic::{Code, transport::Endpoint};
use zip::ZipArchive;

// Local Imports
use super::{client_runs_thermal_suite_over_grpc::HostProcess, documents_and_reports::decode_report, support};
use dokime_client_internal::{Client, ContentArtifactsCreateOptions, EvidenceSubject, ExecutionMode, ReportSubject};
use dokime_protocol::host::evidence::{AnnotationOwner, AnnotationOwnerOwner, ExecutionNoteOwner, NoteWritable, annotation_owner_owner};
use dokime_protocol::host::{CycleSummary, ExecutionState, evidence_subject, execution_outcome, report_subject};
use dokime_protocol::model::{ArtifactScope, Metadata, Termination};
use dokime_runtime::PluginProcess;
use dokime_storage::CONTENT_CHUNK_BYTES;
use harmos_protocol::host::{PluginPlacement, PluginRemote, PluginValue};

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
fn cycle_seal_retains_evidence() -> Result<(), Box<dyn Error>> {
    support::run(Box::pin(async {
        tokio::time::timeout(support::SYSTEM_HANG_GUARD, async {
            // Admit Two Executions Without Starting Them.
            let root = support::tempdir()?;
            let settings = support::settings();
            let mut plugin = PluginProcess::start(&support::thermal_fixture()?, true, &settings.placement).await?;
            let process = HostProcess::start(root.path()).await?;
            let channel = Endpoint::from_shared(process.url.clone())?.connect().await?;
            let client = Client::from_channel(channel, support::client_settings())?;
            let entry = client.plugins.create("thermal", PluginPlacement {
                kind: Some(plugin_placement::Kind::Remote(PluginRemote { url: plugin.endpoint().into() })),
            }, PluginValue { enabled: true }).await?;
            support::plugin_state(&client.plugins, entry, PluginState::Ready).await?;
            let cases = support::materialize(&client, "thermal.thermal", "thermal.thermal.cycle", HashMap::new()).await?;
            let origin = cases[0].origin.clone().unwrap();
            let cycle = client.cycles.create(vec![origin.clone(), origin], Metadata { label: "Final Evidence".into(), ..Default::default() }, false, "").await?.cycle.unwrap();
            let name = cycle.cycle_id.clone();
            let executions = client.executions.list(name.clone(), Default::default(), Default::default(), Default::default()).await?.executions;
            let running = executions[0].summary.as_ref().unwrap().execution_id.clone();
            let unstarted = executions[1].summary.as_ref().unwrap().execution_id.clone();

            // Accept a Note and an Attached File While the Execution Runs.
            client.executions.start(running.clone(), ExecutionMode::Automatic).await?;
            let mut progress = client.executions.progress.watch(running.clone()).await?;
            while let Some(frame) = progress.next().await? { if frame.phase == "prompt" { break; } }
            let execution_owner = AnnotationOwner { owner: Some(AnnotationOwnerOwner { kind: Some(annotation_owner_owner::Kind::Execution(ExecutionNoteOwner { cycle_id: name.clone(), execution_id: running.clone() })) }) };
            let before = client.evidence.notes.create(execution_owner.clone(), NoteWritable { message: "captured-before-seal".into() }).await?.note.unwrap();
            let suite = client.suites.get("thermal.thermal").await?.value.unwrap();
            let document = &suite.templates[0].documents[0];
            let plot = document.sections.iter().flat_map(|section| &section.cards).find_map(|card| match card.body.as_ref()? {
                dokime_protocol::model::card::Body::Plot(plot) => Some(plot),
                _ => None,
            }).unwrap();
            let plot_scope = dokime_protocol::host::DocumentScope { cycle_id: name.clone(), execution_id: running.clone() };
            let document_id = &document.metadata.as_ref().unwrap().identifier;
            let plot_id = &plot.metadata.as_ref().unwrap().identifier;
            let plots = &client.plots.settings;
            let current = plots.get(plot_scope.clone(), document_id, plot_id).await?;
            let mut settings = current.value.unwrap();
            settings.display_points = Some(100);
            settings.traces = plot.traces.clone();
            assert!(!settings.traces.is_empty());
            let saved = plots.set(plot_scope.clone(), document_id, plot_id, settings.clone(), current.revision).await?;
            let bytes = b"execution-source";
            let file = support::native_file(&client, "source", &running, bytes).await?;
            let scope = ArtifactScope { cycle_id: Some(name.clone()), execution_id: Some(running.clone()), ..Default::default() };
            client.content.artifacts.create_with(file.clone(), "source.bin", "application/octet-stream", ContentArtifactsCreateOptions { scope: Some(scope.clone()), ..Default::default() }).await?;

            // Refuse Seal While Naming the Running Execution.
            let refusal = client.cycles.seal(name.clone()).await.unwrap_err();
            assert_eq!(refusal.code(), Code::FailedPrecondition);
            assert!(refusal.message().contains(&running));
            client.executions.stop(running.clone()).await?;
            let mut sealed = false;
            while let Some(frame) = progress.next().await? { sealed |= frame.sealed; }
            assert!(sealed);

            // Refuse Execution Changes but Accept Cycle Evidence Until Cycle Seal.
            let refusal = client.evidence.notes.create(execution_owner, NoteWritable { message: "after".into() }).await.unwrap_err();
            assert_eq!(refusal.code(), Code::FailedPrecondition);
            assert_eq!(refusal.message(), "Execution Is Sealed");
            // Even Resetting the Traces Is a Write. The Saved Settings Remain Readable.
            settings.traces.clear();
            let refusal = plots.set(plot_scope.clone(), document_id, plot_id, settings, saved.revision.clone()).await.unwrap_err();
            assert_eq!(refusal.code(), Code::FailedPrecondition);
            assert_eq!(refusal.message(), "Execution Is Sealed");
            let retained = plots.get(plot_scope, document_id, plot_id).await?;
            assert_eq!(retained.revision, saved.revision);
            assert_eq!(retained.value, saved.value);
            assert!(support::native_file(&client, "late", &running, b"later").await.is_err());
            assert!(client.content.artifacts.create_with(file, "late.bin", "application/octet-stream", ContentArtifactsCreateOptions { scope: Some(scope), ..Default::default() }).await.is_err());
            let cycle_owner = AnnotationOwner { owner: Some(AnnotationOwnerOwner { kind: Some(annotation_owner_owner::Kind::CycleId(name.clone())) }) };
            let note = client.evidence.notes.create(cycle_owner.clone(), NoteWritable { message: "cycle-source".into() }).await?.note.unwrap();
            let data = b"cycle-source";
            let created = client.files.uploads.create(FileMetadata { id: "cycle-source".into(), scope: Some(format!("cycle/{name}")), media_type: "application/octet-stream".into(), expected_length: Some(data.len() as u64), expected_sha256: Some(Sha256::digest(data).to_vec()) }).await?;
            let upload = created.upload.unwrap();
            client.files.uploads.append(upload.clone(), 0, data.to_vec()).await?;
            let file = client.files.uploads.publish(upload, data.len() as u64, Sha256::digest(data).to_vec()).await?.upload.unwrap();
            let scope = ArtifactScope { cycle_id: Some(name.clone()), ..Default::default() };
            let artifact = client.content.artifacts.create_with(file.clone(), "cycle.bin", "application/octet-stream", ContentArtifactsCreateOptions { scope: Some(scope.clone()), ..Default::default() }).await?.artifact.unwrap();

            // Seal Answers Sealed at Once; It Copies No File.
            let admission = client.cycles.seal(name.clone()).await?;
            assert!(admission.receipt.unwrap().completed);
            let retained = admission.cycle.unwrap();
            assert!(retained.sealed);
            assert_eq!(retained.result.as_ref().map(|result| (result.passed, result.failed)), Some((0, 0)));
            let not_run = client.executions.get(unstarted.clone()).await?.execution.unwrap();
            assert_eq!(not_run.summary.as_ref().unwrap().state, ExecutionState::Sealed as i32);
            assert!(!not_run.controls.unwrap().can_start);
            assert!(matches!(not_run.outcome.unwrap().attribution, Some(execution_outcome::Attribution::NotEvaluated(outcome)) if outcome.termination == Termination::NotRun as i32));
            let refusal = client.executions.start(unstarted, ExecutionMode::Automatic).await.unwrap_err();
            assert!(refusal.message().contains(&name));
            assert!(client.evidence.notes.create(cycle_owner, NoteWritable { message: "late".into() }).await.is_err());
            assert!(client.content.artifacts.create_with(file, "late-cycle.bin", "application/octet-stream", ContentArtifactsCreateOptions { scope: Some(scope), ..Default::default() }).await.is_err());
            assert!(client.files.uploads.create(FileMetadata { scope: Some(format!("cycle/{name}")), ..Default::default() }).await.is_err());

            // The Sealed Report and the Archive Holding It Are Built Once; Every Download Returns the Same Files.
            let report_subject = ReportSubject { kind: Some(report_subject::Kind::Cycle(name.clone())) };
            let evidence_subject = EvidenceSubject { kind: Some(evidence_subject::Kind::Cycle(name.clone())) };
            let mut reports = Vec::new();
            let mut archives = Vec::new();
            for _ in 0..2 {
                let report = client.reports.create(report_subject.clone()).await?.file.unwrap();
                let archive = client.evidence.archive(evidence_subject.clone()).await?.file.unwrap();
                assert!(client.files.delete(archive.clone()).await.is_err());
                for (file, outputs) in [(report, &mut reports), (archive, &mut archives)] {
                    let mut bytes = Vec::new();
                    while (bytes.len() as u64) < file.length {
                        let part = client.files.read(file.clone(), bytes.len() as u64, CONTENT_CHUNK_BYTES as u64).await?;
                        assert!(!part.data.is_empty());
                        bytes.extend(part.data);
                    }
                    assert_eq!(Sha256::digest(&bytes).as_slice(), file.sha256);
                    outputs.push(bytes);
                }
            }
            assert_eq!(Sha256::digest(&archives[0]), Sha256::digest(&archives[1]));
            assert_eq!(Sha256::digest(&reports[0]), Sha256::digest(&reports[1]));
            let mut archive = ZipArchive::new(Cursor::new(&archives[0]))?;
            let mut html = Vec::new();
            archive.by_name("report.html")?.read_to_end(&mut html)?;
            for report in [&reports[0], &reports[1], &html] {
                let capture = decode_report(report)?;
                assert_eq!(capture.executions.len(), 2);
                assert!(capture.executions.iter().any(|execution| matches!(execution.detail.as_ref().unwrap().execution.as_ref().unwrap().outcome.as_ref().unwrap().attribution.as_ref(), Some(execution_outcome::Attribution::NotEvaluated(outcome)) if outcome.termination == Termination::NotRun as i32)));
            }
            assert_eq!(html, reports[0]);
            let (_directory, catalog) = support::catalog(&archives[0])?;
            let cycle: Vec<u8> = catalog.query_row("SELECT cycle FROM archive WHERE subject='cycle'", [], |row| row.get(0))?;
            assert_eq!(CycleSummary::decode(cycle.as_slice())?.updated_at, retained.updated_at);
            let noted = |id: &str, owned: bool| -> rusqlite::Result<bool> {
                catalog.query_row("SELECT EXISTS(SELECT 1 FROM notes WHERE id=?1 AND (execution IS NULL)=?2)", rusqlite::params![id, !owned], |row| row.get(0))
            };
            assert!(noted(&note.note_id, false)? && noted(&before.note_id, true)?);
            let artifacts: Vec<Vec<u8>> = catalog.prepare("SELECT artifact FROM files WHERE execution IS NULL AND artifact IS NOT NULL")?.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
            assert!(artifacts.iter().any(|stored| dokime_storage::StoredArtifact::decode(stored.as_slice()).is_ok_and(|stored| stored.artifact.is_some_and(|saved| saved.artifact_id == artifact.artifact_id))));

            // The Seal and the Built Archive Survive Host Restart.
            let built = client.evidence.archive(evidence_subject.clone()).await?.file;
            process.close().await?;
            let process = HostProcess::start(root.path()).await?;
            let client = Client::from_channel(Endpoint::from_shared(process.url.clone())?.connect().await?, support::client_settings())?;
            assert!(client.cycles.get(name.clone()).await?.cycle.unwrap().sealed);
            assert_eq!(client.evidence.archive(evidence_subject).await?.file, built);
            let replay = client.cycles.seal(name).await?;
            assert!(replay.cycle.unwrap().sealed);
            process.close().await?;
            plugin.close().await?;
            Ok(())
        }).await?
    }))
}

#[test]
fn cycle_seal_writes_no_temporary_files() -> Result<(), Box<dyn Error>> {
    support::run(Box::pin(async {
        tokio::time::timeout(support::SYSTEM_HANG_GUARD, async {
            // Start the Host with Its Own Temporary Directory.
            let root = support::tempdir()?;
            let temporary = support::tempdir()?;
            let report_directory = temporary.path().join("reports");
            fs::create_dir(&report_directory)?;
            let mut environment = Vec::new();
            for key in ["TMP", "TEMP", "TMPDIR"] {
                environment.push((key, report_directory.as_os_str().to_owned()));
            }
            let process = HostProcess::start_with_clock(root.path(), &environment, true).await?;
            let client = Client::from_channel(Endpoint::from_shared(process.url.clone())?.connect().await?, support::client_settings())?;
            let settings = support::settings();
            let mut plugin = PluginProcess::start(&support::thermal_fixture()?, true, &settings.placement).await?;
            let entry = client.plugins.create("thermal", PluginPlacement {
                kind: Some(plugin_placement::Kind::Remote(PluginRemote { url: plugin.endpoint().into() })),
            }, PluginValue { enabled: true }).await?;
            support::plugin_state(&client.plugins, entry, PluginState::Ready).await?;
            let cases = support::materialize(&client, "thermal.thermal", "thermal.thermal.cycle", HashMap::new()).await?;
            let cycle = client.cycles.create(vec![cases[0].origin.clone().unwrap()], Metadata { label: "Report Failure".into(), ..Default::default() }, false, "").await?.cycle.unwrap();
            let name = cycle.cycle_id;

            // Obstruct Temporary Files: the Report Renders in Memory and the Archive Streams Into Storage, So Neither Needs One.
            fs::remove_dir(&report_directory)?;
            fs::write(&report_directory, b"Obstruct Temporary Reports")?;
            assert!(client.cycles.seal(name.clone()).await?.cycle.unwrap().sealed);
            let subject = EvidenceSubject { kind: Some(evidence_subject::Kind::Cycle(name.clone())) };
            client.evidence.archive(subject).await?;
            let execution = client.executions.list(name.clone(), Default::default(), Default::default(), Default::default()).await?.executions.remove(0);
            assert!(matches!(execution.outcome.as_ref().unwrap().attribution.as_ref(), Some(execution_outcome::Attribution::NotEvaluated(outcome)) if outcome.termination == Termination::NotRun as i32));
            let database = Connection::open(root.path().join("evidence/storage.sqlite3"))?;
            let reports: i64 = database.query_row("SELECT COUNT(*) FROM storage_files WHERE id LIKE 'report/%' AND scope LIKE '%cycle%' AND finished IS NOT NULL AND id NOT IN (SELECT id FROM deleted_files)", [], |row| row.get(0))?;
            let archives: i64 = database.query_row("SELECT COUNT(*) FROM storage_files WHERE id LIKE 'temporary-evidence/%' AND finished IS NOT NULL AND id NOT IN (SELECT id FROM deleted_files)", [], |row| row.get(0))?;
            assert_eq!((reports, archives), (1, 1));
            assert_eq!(fs::read(&report_directory)?, b"Obstruct Temporary Reports");
            process.close().await?;
            plugin.close().await?;
            Ok(())
        }).await?
    }))
}
