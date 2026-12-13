/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Sealed Executions Another Host Exported

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;
use std::io::{Read, Seek, Write};

// Third Party Imports
use arrow_array::{Array, ArrayRef, RecordBatch, StructArray, TimestampNanosecondArray, UInt64Array};
use arrow_ipc::reader::FileReader;
use prost::Message;
use prost_types::Timestamp;
use sha2::{Digest, Sha256};
use zip::ZipArchive;

// Local Imports
use crate::StoredArtifact;
use crate::content::{NATIVE, NativeExecution};
use crate::{Error, Execution, ExecutionState, Result, Store};
use dokime_protocol::host::evidence::OperatorNote;
use dokime_protocol::model::{Provenance, Termination};

/* === Constants === */

/// The Most Samples One Import Run Gathers Before Storage Admits It.
const IMPORT_RUN_ROWS: usize = 64 * 1024;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The Execution an Archive Held, Whether This Import Stored It or Found It Already Stored, and the Artifacts the
/// Host Republishes Into Its Native Files, Copied From the Same Archive.
pub struct Imported<R> {
    pub execution: String,
    pub created: bool,
    pub artifacts: Vec<ImportedArtifact>,
    pub notes: Vec<OperatorNote>,
    archive: ZipArchive<R>,
}

/// Consecutive Samples Gathered Across Exported Batches, Admitted Together.
#[derive(Default)]
struct Run {
    first: u64,
    times: Vec<i64>,
    values: Vec<ArrayRef>,
}

/// An Imported Artifact's Stored Record and Its File's Member, With the Length and SHA-256 Its Manifest Lists.
#[derive(Clone, Debug)]
pub struct ImportedArtifact {
    pub stored: StoredArtifact,
    pub length: u64,
    pub sha256: Vec<u8>,
    member: String,
}

/// A Member's Size and SHA-256 as the Manifest Lists Them.
struct Listed {
    size: u64,
    sha256: String,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    /// Store the Sealed Execution an Evidence Archive Holds, Exactly as the Host That Ran It Sealed It.
    ///
    /// Every member is checked against the archive's manifest first. The execution keeps its identity, origin,
    /// evidence, samples, outcome and seal time; this store seals its own copy and records the running host and its
    /// seal as provenance. Importing the same sealed execution again changes nothing.
    pub async fn import_execution<R: Read + Seek>(&self, archive: R, imported_at: Timestamp) -> Result<Imported<R>> {
        let mut archive = ZipArchive::new(archive)?;
        let manifest = manifest(&mut archive)?;
        let native = NativeExecution::decode(member(&mut archive, &manifest, NATIVE)?.as_slice())?;
        let sealed = Execution::decode(native.execution.as_slice())?;
        let identifier = sealed.identifier.clone();
        let sealed_at = sealed.sealed_at.ok_or_else(|| refused("Select an Archive of a Sealed Execution"))?;
        let outcome = sealed.outcome.clone().ok_or_else(|| refused("Select an Archive Holding the Execution's Outcome"))?;
        let termination = Termination::try_from(sealed.termination).map_err(|_| refused("Select an Archive With a Known Termination"))?;
        match self.cut(&identifier) {
            Err(Error::NotFound(_)) => {}
            Err(error) => return Err(error),
            Ok(cut) => {
                let stored = cut.execution.provenance.as_ref().map_or(cut.seal.as_slice(), |provenance| provenance.seal.as_slice());
                if cut.state == ExecutionState::Sealed && stored == native.seal.as_slice() {
                    let artifacts = artifacts(&manifest, &native)?;
                    return Ok(Imported {
                        execution: identifier,
                        created: false,
                        artifacts,
                        notes: native.notes,
                        archive,
                    });
                }
                return Err(Error::Conflict(format!(
                    "Import Execution: Execution {identifier} Is Already Stored With Different Evidence; Delete It Before Importing This Archive"
                )));
            }
        }
        let provenance = Provenance {
            host: native.host.clone(),
            seal: native.seal.clone(),
            imported_at: Some(imported_at),
        };
        let admitted = Execution {
            outcome: None,
            termination: Termination::Unspecified as i32,
            sealed_at: None,
            provenance: Some(provenance),
            ..sealed
        };
        self.bind_executions([(&admitted, native.case.as_str(), native.label.as_str())])?;
        let names = native.streams.iter().map(|stream| stream.name.clone()).collect::<Vec<_>>();
        self.open_streams(&identifier, &names)?;
        self.append_all(&identifier, &native.evidence).await?;
        for stream in &native.streams {
            let bytes = member(&mut archive, &manifest, &stream.member)?;
            let reader = FileReader::try_new(std::io::Cursor::new(bytes), None)?;
            let mut run = Run::default();
            for batch in reader {
                self.import_batch(&identifier, &stream.name, &batch?, &mut run).await?;
            }
            self.admit_run(&identifier, &stream.name, &mut run).await?;
        }
        self.close_streams(&identifier)?;
        self.close(&identifier, termination, outcome).await?;
        self.seal(&identifier, sealed_at)?;
        let artifacts = artifacts(&manifest, &native)?;
        Ok(Imported {
            execution: identifier,
            created: true,
            artifacts,
            notes: native.notes,
            archive,
        })
    }

    /// Every Sealed Execution, Each Marked When It Is an Import.
    pub fn sealed_executions(&self) -> Result<Vec<(String, bool)>> {
        let connection = self.reader()?;
        let mut statement = connection.prepare("SELECT id,payload FROM executions WHERE state=2 ORDER BY id")?;
        let sealed = statement.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?)))?;
        let mut executions = Vec::new();
        for row in sealed {
            let (identifier, payload) = row?;
            executions.push((identifier, Execution::decode(payload.as_slice())?.provenance.is_some()));
        }
        Ok(executions)
    }

    /// Whether This Host Deleted the Execution, So Sync Neither Brings It Back Nor Keeps Sharing It.
    pub fn deleted(&self, execution: &str) -> Result<bool> {
        Ok(self.reader()?.query_row("SELECT EXISTS(SELECT 1 FROM deletions WHERE execution=?1)", [execution], |row| row.get(0))?)
    }

    /// Gather One Exported Batch Into the Run of Consecutive Sequences, Admitting the Run at a Gap or Once It Fills.
    ///
    /// Exports hold small stored chunks, so admitting each batch on its own would cost one storage mutation, and one
    /// flush wait, per few dozen samples.
    async fn import_batch(&self, execution: &str, stream: &str, batch: &RecordBatch, run: &mut Run) -> Result<()> {
        let metadata = batch
            .column_by_name("_storage")
            .and_then(|column| column.as_any().downcast_ref::<StructArray>())
            .ok_or(Error::Corrupt("exported sample metadata layout differs"))?;
        let sequences = metadata
            .column_by_name("sequence")
            .and_then(|column| column.as_any().downcast_ref::<UInt64Array>())
            .ok_or(Error::Corrupt("exported sample sequences differ"))?;
        let times = metadata
            .column_by_name("source_time")
            .and_then(|column| column.as_any().downcast_ref::<TimestampNanosecondArray>())
            .ok_or(Error::Corrupt("exported sample times differ"))?;
        let payload = batch.column_by_name("payload").ok_or(Error::Corrupt("exported sample payload differs"))?;
        let mut start = 0;
        while start < batch.num_rows() {
            let mut end = start + 1;
            while end < batch.num_rows() && sequences.value(end) == sequences.value(end - 1) + 1 {
                end += 1;
            }
            if run.first + run.times.len() as u64 != sequences.value(start) || run.times.len() >= IMPORT_RUN_ROWS {
                self.admit_run(execution, stream, run).await?;
            }
            if run.times.is_empty() {
                run.first = sequences.value(start);
            }
            run.times.extend((start..end).map(|row| if times.is_null(row) { 0 } else { times.value(row) }));
            run.values.push(payload.slice(start, end - start));
            start = end;
        }
        Ok(())
    }

    /// Admit the Gathered Run Under Its Original Sequences and Source Times, Leaving It Empty.
    async fn admit_run(&self, execution: &str, stream: &str, run: &mut Run) -> Result<()> {
        if run.times.is_empty() {
            return Ok(());
        }
        let parts = run.values.iter().map(|part| part.as_ref()).collect::<Vec<_>>();
        let values = arrow_select::concat::concat(&parts)?;
        self.append_values(execution, stream, run.first, &run.times, &values).await?;
        *run = Run::default();
        Ok(())
    }
}

impl<R: Read + Seek> Imported<R> {
    /// Copy an Artifact's File From the Archive; Whoever Stores It Checks the Bytes Against Its Listed Digest.
    pub fn copy_artifact(&mut self, artifact: &ImportedArtifact, output: &mut impl Write) -> Result<u64> {
        Ok(std::io::copy(&mut self.archive.by_name(&artifact.member)?, output)?)
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn refused(action: &str) -> Error {
    Error::Invalid(format!("Import Execution: {action}"))
}

/// Each Member's Size and SHA-256, as the Archive's Manifest Lists Them.
fn manifest<R: Read + Seek>(archive: &mut ZipArchive<R>) -> Result<HashMap<String, Listed>> {
    let mut bytes = Vec::new();
    archive.by_name("manifest.json").map_err(|_| refused("Select an Evidence Archive With Its Manifest"))?.read_to_end(&mut bytes)?;
    let manifest: serde_json::Value = serde_json::from_slice(&bytes)?;
    let entries = manifest["entries"].as_array().ok_or_else(|| refused("Select an Evidence Archive With a Complete Manifest"))?;
    entries
        .iter()
        .map(|entry| match (entry["path"].as_str(), entry["size"].as_u64(), entry["sha256"].as_str()) {
            (Some(path), Some(size), Some(sha256)) => Ok((path.to_owned(), Listed { size, sha256: sha256.to_owned() })),
            _ => Err(refused("Select an Evidence Archive With a Complete Manifest")),
        })
        .collect()
}

/// Each Artifact's Record With Its File's Member as the Manifest Lists It.
fn artifacts(manifest: &HashMap<String, Listed>, native: &NativeExecution) -> Result<Vec<ImportedArtifact>> {
    native
        .artifacts
        .iter()
        .map(|artifact| {
            let listed = manifest.get(&artifact.member).ok_or_else(|| refused("Select an Archive Whose Manifest Lists Every Artifact"))?;
            let sha256 = (0..listed.sha256.len())
                .step_by(2)
                .map(|at| listed.sha256.get(at..at + 2).and_then(|pair| u8::from_str_radix(pair, 16).ok()))
                .collect::<Option<Vec<_>>>()
                .filter(|digest| digest.len() == 32)
                .ok_or_else(|| refused("Select an Evidence Archive With a Complete Manifest"))?;
            Ok(ImportedArtifact {
                stored: StoredArtifact::decode(artifact.stored.as_slice())?,
                length: listed.size,
                sha256,
                member: artifact.member.clone(),
            })
        })
        .collect()
}

/// A Member's Bytes, Refused Unless They Match the Manifest.
fn member<R: Read + Seek>(archive: &mut ZipArchive<R>, manifest: &HashMap<String, Listed>, path: &str) -> Result<Vec<u8>> {
    let listed = manifest.get(path).ok_or_else(|| refused("Select an Archive Exported by a Host That Supports Import"))?;
    let mut bytes = Vec::new();
    archive.by_name(path)?.read_to_end(&mut bytes)?;
    if hex(&Sha256::digest(&bytes)) != listed.sha256 {
        return Err(refused("Select an Undamaged Archive; a Member Differs From Its Manifest"));
    }
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/* === Tests === */
