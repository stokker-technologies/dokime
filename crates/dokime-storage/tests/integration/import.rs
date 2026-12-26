/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::io::{Cursor, Read, Write};
use std::num::NonZeroUsize;

// Third Party Imports
use arrow_array::{Array, StructArray, TimestampNanosecondArray, UInt64Array};

use prost::Message;
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

// Local Imports
use super::fixture;
use dokime_protocol::host::evidence::OperatorNote;
use dokime_protocol::host::execution_outcome;
use dokime_protocol::host::{ExecutionOutcome, UnevaluatedOutcome};
use dokime_protocol::model::{ArtifactMetadata, Termination};
use dokime_storage::persisted::Scope;
use dokime_storage::{ArchivedContent, ArchivedNativeFile, Error, Evidence, ExecutionState, Result, Store, StoredArtifact};
use harmos_protocol::model::{FileMetadata, FileReference};
use harmos_storage::{Identifier, MutationId, MutationItem};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

fn content() -> Result<ArchivedContent> {
    let data = b"time,value\n0,1\n";
    let digest = Sha256::digest(data).to_vec();
    let reference = FileReference {
        metadata: Some(FileMetadata {
            id: "upload".into(),
            scope: Some("execution/execution".into()),
            media_type: "text/csv".into(),
            expected_length: Some(data.len() as u64),
            expected_sha256: Some(digest.clone()),
        }),
        length: data.len() as u64,
        sha256: digest,
        ..Default::default()
    };
    let artifact = StoredArtifact {
        artifact: Some(ArtifactMetadata {
            artifact_id: "trace".into(),
            upload_id: "upload".into(),
            filename: "trace.csv".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    Ok(ArchivedContent {
        host: "host-a".into(),
        files: vec![ArchivedNativeFile {
            reference,
            source: Box::new(Cursor::new(data.to_vec())),
        }],
        artifacts: vec![artifact.encode_to_vec()],
        notes: vec![OperatorNote {
            note_id: "note".into(),
            author: Some("local-client".into()),
            message: "Fixture reseated before the run".into(),
            ..Default::default()
        }],
        ..Default::default()
    })
}

/// An Execution's Evidence Without Its Host-Local Positions.
fn evidence(store: &Store) -> Result<Vec<Evidence>> {
    let through = store.cut("execution")?.frontier;
    Ok(store
        .evidence_page("execution", 0, through, NonZeroUsize::new(1024).unwrap())?
        .into_iter()
        .map(|entry| Evidence { position: 0, ..entry })
        .collect())
}

fn telemetry(archive: &[u8]) -> Result<Vec<u8>> {
    let mut zip = ZipArchive::new(Cursor::new(archive))?;
    let mut bytes = Vec::new();
    zip.by_name("telemetry/001 readings.arrow")?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Every Exported Sample's Sequence, Source Time and Payload, Whatever Batches Hold Them.
fn samples(archive: &[u8]) -> Result<Vec<(u64, i64, String)>> {
    let reader = arrow_ipc::reader::FileReader::try_new(Cursor::new(telemetry(archive)?), None)?;
    let mut rows = Vec::new();
    for batch in reader {
        let batch = batch?;
        let metadata =
            batch.column_by_name("_storage").and_then(|column| column.as_any().downcast_ref::<StructArray>()).expect("sample metadata");
        let sequences =
            metadata.column_by_name("sequence").and_then(|column| column.as_any().downcast_ref::<UInt64Array>()).expect("sequences");
        let times = metadata
            .column_by_name("source_time")
            .and_then(|column| column.as_any().downcast_ref::<TimestampNanosecondArray>())
            .expect("times");
        let payload = batch.column_by_name("payload").expect("payload");
        for row in 0..batch.num_rows() {
            rows.push((sequences.value(row), times.value(row), format!("{:?}", payload.slice(row, 1))));
        }
    }
    Ok(rows)
}

/* === Tests === */

#[tokio::test(flavor = "multi_thread")]
async fn sealed_execution_imports_into_another_store_unchanged() -> Result<()> {
    // Seal an Execution With Evidence and Two Gapped Sample Runs on Host A
    let first = tempfile::tempdir()?;
    let (source, _source_attached) = Store::open_attached(first.path()).await?;
    let execution = dokime_storage::Execution {
        operator: "Ada".into(),
        machine: "Bench A".into(),
        ..fixture::execution()
    };
    source.create(&execution)?;
    source.open_stream("execution", "readings")?;
    for (step, kind) in [("measure", "step:start"), ("measure", "record:reading"), ("measure", "step:end")] {
        let entry = Evidence {
            step: step.into(),
            kind: kind.into(),
            source_ns: 7,
            ..Default::default()
        };
        source.append("execution", entry).await?;
    }
    let mut samples = fixture::samples(300);
    samples.drain(100..150);
    source.append_samples("execution", &samples).await?;
    source.close_streams("execution")?;
    let outcome = ExecutionOutcome {
        attribution: Some(execution_outcome::Attribution::NotEvaluated(UnevaluatedOutcome::default())),
    };
    source.close("execution", Termination::Completed, outcome.clone()).await?;
    source.seal("execution", prost_types::Timestamp { seconds: 42, nanos: 0 })?;
    let mut archive = Vec::new();
    source.write_execution_archive("execution", &mut archive, content()?)?;

    // Import It on Host B, Twice
    let second = tempfile::tempdir()?;
    let (target, _target_attached) = Store::open_attached(second.path()).await?;
    let imported_at = prost_types::Timestamp { seconds: 99, nanos: 0 };
    let imported = target.import_execution(Cursor::new(&archive), imported_at).await?;
    assert_eq!(imported.execution, "execution");

    // The Copy Stays an Interrupted Import Until the Caller Seals It
    assert_eq!(target.interrupted_imports()?, vec!["execution".to_owned()]);
    assert_ne!(target.cut("execution")?.state, ExecutionState::Sealed);
    target.seal("execution", imported.seal.expect("a new copy seals once its content is restored"))?;
    assert!(target.interrupted_imports()?.is_empty());
    let again = target.import_execution(Cursor::new(&archive), imported_at).await?;
    assert!(again.seal.is_none() && again.execution == "execution");

    // Its Artifact Comes Back With Its Record, Its Listed Digest and Its Bytes, and Its Notes With It
    for mut copy in [imported, again] {
        assert_eq!(copy.notes.iter().map(|note| note.message.as_str()).collect::<Vec<_>>(), ["Fixture reseated before the run"]);
        let artifact = copy.artifacts.first().cloned().expect("the archive lists its artifact");
        let metadata = artifact.stored.artifact.clone().expect("imported artifacts keep metadata");
        assert_eq!((metadata.artifact_id.as_str(), metadata.filename.as_str()), ("trace", "trace.csv"));
        let mut bytes = Vec::new();
        assert_eq!(copy.copy_artifact(&artifact, &mut bytes)?, artifact.length);
        assert_eq!(bytes, b"time,value\n0,1\n");
        assert_eq!(artifact.sha256, Sha256::digest(&bytes).to_vec());
    }

    // The Copy Is Sealed Locally, Keeps Its Outcome and Records Where It Ran
    let origin = source.cut("execution")?;
    let copy = target.cut("execution")?;
    assert_eq!(copy.state, ExecutionState::Sealed);
    assert_eq!(copy.execution.outcome, Some(outcome));
    assert_eq!(copy.execution.termination, Termination::Completed as i32);
    assert_eq!(copy.execution.sealed_at, origin.execution.sealed_at);
    assert_eq!(copy.execution.origin, origin.execution.origin);
    let provenance = copy.execution.provenance.clone().expect("imported executions record provenance");
    assert_eq!(provenance.host, "host-a");
    assert_eq!((copy.execution.operator.as_str(), copy.execution.machine.as_str()), ("Ada", "Bench A"));
    assert_eq!(provenance.seal, origin.seal);
    assert_eq!(provenance.imported_at, Some(imported_at));
    assert_eq!(evidence(&target)?, evidence(&source)?);

    // Samples Keep Their Sequences, Gap and Values Byte for Byte
    let mut exported = Vec::new();
    target.write_execution_archive("execution", &mut exported, content()?)?;
    assert_eq!(telemetry(&exported)?, telemetry(&archive)?);

    // A Copy Exported Again Still Names the Host That Ran It
    let third = tempfile::tempdir()?;
    let (relay, _relay_attached) = Store::open_attached(third.path()).await?;
    let relayed = relay.import_execution(Cursor::new(&exported), imported_at).await?;
    relay.seal("execution", relayed.seal.expect("a new copy seals"))?;
    let relayed = relay.cut("execution")?.execution.provenance.expect("relayed executions keep provenance");
    assert_eq!((relayed.host.as_str(), relayed.seal.as_slice()), ("host-a", origin.seal.as_slice()));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn damaged_archives_are_refused() -> Result<()> {
    // Seal and Export an Execution
    let first = tempfile::tempdir()?;
    let (source, _source_attached) = Store::open_attached(first.path()).await?;
    source.create(&fixture::execution())?;
    let outcome = ExecutionOutcome {
        attribution: Some(execution_outcome::Attribution::NotEvaluated(UnevaluatedOutcome::default())),
    };
    source.close("execution", Termination::Completed, outcome).await?;
    source.seal("execution", Default::default())?;
    let mut archive = Vec::new();
    source.write_execution_archive("execution", &mut archive, content()?)?;

    // Rewrite the Archive With One Byte of the Catalog Flipped
    let mut zip = ZipArchive::new(Cursor::new(&archive))?;
    let mut damaged = ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        let name = entry.name()?.into_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;
        if name == dokime_storage::archive::CATALOG {
            bytes[0] ^= 0x01;
        }
        damaged.start_file(name, SimpleFileOptions::default())?;
        damaged.write_all(&bytes)?;
    }
    let damaged = damaged.finish()?.into_inner();
    let second = tempfile::tempdir()?;
    let (target, _target_attached) = Store::open_attached(second.path()).await?;
    let result = target.import_execution(Cursor::new(&damaged), Default::default()).await;
    assert!(matches!(result, Err(Error::Invalid(_))), "a damaged archive must not import");
    assert!(matches!(target.cut("execution"), Err(Error::NotFound(_))));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn interrupted_imports_are_discarded_and_import_again() -> Result<()> {
    // Seal and Export an Execution With Samples
    let first = tempfile::tempdir()?;
    let (source, _source_attached) = Store::open_attached(first.path()).await?;
    source.create(&fixture::execution())?;
    source.open_stream("execution", "readings")?;
    let entry = Evidence {
        step: "measure".into(),
        kind: "step:start".into(),
        ..Default::default()
    };
    source.append("execution", entry).await?;
    source.append_samples("execution", &fixture::samples(50)).await?;
    source.close_streams("execution")?;
    let outcome = ExecutionOutcome {
        attribution: Some(execution_outcome::Attribution::NotEvaluated(UnevaluatedOutcome::default())),
    };
    source.close("execution", Termination::Completed, outcome).await?;
    source.seal("execution", Default::default())?;
    let mut archive = Vec::new();
    source.write_execution_archive("execution", &mut archive, content()?)?;

    // A Damaged Stream Member Fails the Import After It Began
    let mut zip = ZipArchive::new(Cursor::new(&archive))?;
    let mut damaged = ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        let name = entry.name()?.into_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;
        if name == "telemetry/001 readings.arrow" {
            let last = bytes.len() - 1;
            bytes[last] ^= 0x01;
        }
        damaged.start_file(name, SimpleFileOptions::default())?;
        damaged.write_all(&bytes)?;
    }
    let damaged = damaged.finish()?.into_inner();
    let second = tempfile::tempdir()?;
    let (target, target_attached) = Store::open_attached(second.path()).await?;
    let result = target.import_execution(Cursor::new(&damaged), Default::default()).await;
    assert!(matches!(result, Err(Error::Invalid(_))), "a damaged stream must not import");
    assert_eq!(target.interrupted_imports()?, vec!["execution".to_owned()]);
    assert_ne!(target.cut("execution")?.state, ExecutionState::Sealed);

    // Discarding the Partial Copy and Its Content Lets the Archive Import Again
    let deletion = MutationId {
        window: target_attached.storage().mutation_window()?.id,
        key: Identifier::new("discard-import").expect("a valid mutation key"),
    };
    target_attached.storage().mutate_once(&deletion, vec![MutationItem::DeleteScope(Scope::Execution("execution").identifier()?)]).await?;
    target.discard_import("execution")?;
    assert!(target.interrupted_imports()?.is_empty());
    assert!(matches!(target.cut("execution"), Err(Error::NotFound(_))));
    let imported = target.import_execution(Cursor::new(&archive), Default::default()).await?;
    target.seal("execution", imported.seal.expect("a new copy seals"))?;
    assert_eq!(target.cut("execution")?.state, ExecutionState::Sealed);
    assert_eq!(evidence(&target)?, evidence(&source)?);

    // Only an Interrupted Import Can Be Discarded
    assert!(matches!(target.discard_import("execution"), Err(Error::Invalid(_))));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn long_sample_streams_import_in_few_writes() -> Result<()> {
    // A Stream Recorded in Many Small Chunks Exports Them as Many Small Batches
    let first = tempfile::tempdir()?;
    let (source, _source_attached) = Store::open_attached(first.path()).await?;
    source.create(&fixture::execution())?;
    source.open_stream("execution", "readings")?;
    for chunk in fixture::samples(20_000).chunks(1000) {
        source.append_samples("execution", chunk).await?;
    }
    source.close_streams("execution")?;
    let outcome = ExecutionOutcome {
        attribution: Some(execution_outcome::Attribution::NotEvaluated(UnevaluatedOutcome::default())),
    };
    source.close("execution", Termination::Completed, outcome).await?;
    source.seal("execution", prost_types::Timestamp { seconds: 42, nanos: 0 })?;
    let mut archive = Vec::new();
    source.write_execution_archive("execution", &mut archive, content()?)?;

    // Importing Gathers Them Into Long Runs, Well Within the Store's Mutation Receipts
    let second = tempfile::tempdir()?;
    let (target, _target_attached) = Store::open_attached(second.path()).await?;
    let imported = target.import_execution(Cursor::new(&archive), prost_types::Timestamp { seconds: 50, nanos: 0 }).await?;
    target.seal("execution", imported.seal.expect("a new copy seals"))?;
    let mut exported = Vec::new();
    target.write_execution_archive("execution", &mut exported, content()?)?;
    let (copied, recorded) = (samples(&exported)?, samples(&archive)?);
    assert_eq!(recorded.len(), 20_000);
    assert_eq!(copied, recorded);
    Ok(())
}
