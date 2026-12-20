/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// A Failed Import Leaves Nothing Behind

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::error::Error;
use std::io::{Cursor, Read, Write};

// Third Party Imports
use harmos_protocol::model::{FileMetadata, FileReference};
use prost::Message;
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

// Local Imports
use super::growing_artifacts::{operations, settings};
use crate::Host;
use dokime_protocol::host::execution_outcome;
use dokime_protocol::host::{ExecutionOutcome, UnevaluatedOutcome};
use dokime_protocol::model::{ArtifactMetadata, ArtifactScope, Origin, PluginRun, Termination, origin};
use dokime_storage::{ArchivedContent, ArchivedNativeFile, Execution, ExecutionState, StoredArtifact};
use dokime_test_support::credentials;

/* === Constants === */

const DATA: &[u8] = b"time,value\n0,1\n";

/* === Private Functions === */

/// One Artifact of the Execution, With Its Bytes.
fn content() -> ArchivedContent {
    let digest = Sha256::digest(DATA).to_vec();
    let reference = FileReference {
        metadata: Some(FileMetadata {
            id: "upload".into(),
            scope: Some("execution/execution".into()),
            media_type: "text/csv".into(),
            expected_length: Some(DATA.len() as u64),
            expected_sha256: Some(digest.clone()),
        }),
        length: DATA.len() as u64,
        sha256: digest,
        ..Default::default()
    };
    let artifact = StoredArtifact {
        artifact: Some(ArtifactMetadata {
            artifact_id: "trace".into(),
            upload_id: "upload".into(),
            filename: "trace.csv".into(),
            scope: Some(ArtifactScope {
                execution_id: Some("execution".into()),
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    ArchivedContent {
        host: "host-a".into(),
        files: vec![ArchivedNativeFile {
            reference,
            source: Box::new(Cursor::new(DATA.to_vec())),
        }],
        artifacts: vec![artifact.encode_to_vec()],
        ..Default::default()
    }
}

/// The Archive With One Byte of the Artifact Flipped; Its Execution and Streams Still Import.
fn damaged(archive: &[u8]) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut zip = ZipArchive::new(Cursor::new(archive))?;
    let mut damaged = ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        let name = entry.name()?.into_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;
        if name.ends_with("trace.csv") {
            bytes[0] ^= 0x01;
        }
        damaged.start_file(name, SimpleFileOptions::default())?;
        damaged.write_all(&bytes)?;
    }
    Ok(damaged.finish()?.into_inner())
}

/* === Tests === */

#[test]
fn an_import_that_fails_after_storing_its_execution_leaves_no_sealed_copy() -> Result<(), Box<dyn Error>> {
    credentials::run(Box::pin(async {
        // Seal and Export an Execution With an Artifact on Host A
        let first = credentials::tempdir()?;
        let source = Host::open(first.path(), settings(), operations()).await?;
        source.store.create(&Execution {
            identifier: "execution".into(),
            cycle: "cycle".into(),
            origin: Some(Origin {
                kind: Some(origin::Kind::PluginRun(PluginRun {
                    plugin: "plugin".into(),
                    template: "template".into(),
                    digest: vec![1],
                    started_at: Some(Default::default()),
                    test_case: Some(Default::default()),
                })),
            }),
            ..Default::default()
        })?;
        let outcome = ExecutionOutcome {
            attribution: Some(execution_outcome::Attribution::NotEvaluated(UnevaluatedOutcome::default())),
        };
        source.store.close("execution", Termination::Completed, outcome).await?;
        source.store.seal("execution", Default::default())?;
        let mut archive = Vec::new();
        source.store.write_execution_archive("execution", &mut archive, content())?;
        source.shutdown().await?;

        // Host B Stores the Execution, Then Refuses the Damaged Artifact; Nothing of the Import Remains
        let second = credentials::tempdir()?;
        let target = Host::open(second.path(), settings(), operations()).await?;
        assert!(target.import_execution(&damaged(&archive)?).await.is_err());
        assert!(target.store.cut("execution").is_err(), "a failed import must not stay visible");
        assert!(target.store.interrupted_imports()?.is_empty());

        // The Undamaged Archive Then Imports and Seals With Its Artifact
        assert_eq!(target.import_execution(&archive).await?, "execution");
        assert_eq!(target.store.cut("execution")?.state, ExecutionState::Sealed);
        target.shutdown().await?;
        Ok(())
    }))
}
