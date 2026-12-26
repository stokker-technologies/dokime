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
use std::io::{Read, Seek, Write};

// Third Party Imports
use arrow_array::{Array, ArrayRef, RecordBatch, StructArray, TimestampNanosecondArray, UInt64Array};
use arrow_ipc::reader::FileReader;
use prost::Message;
use prost_types::Timestamp;
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
use zip::ZipArchive;

// Local Imports
use crate::StoredArtifact;
use crate::archive::CATALOG;
use crate::{Error, Evidence, Execution, ExecutionState, Result, Store};
use dokime_protocol::host::evidence::OperatorNote;
use dokime_protocol::model::{Provenance, Termination};

/* === Constants === */

/// The Most Samples One Import Run Gathers Before Storage Admits It.
const IMPORT_RUN_ROWS: usize = 64 * 1024;

/// Facts Admitted per Storage Mutation, So an Import's Memory Stays Flat Over Any Run Length.
const IMPORT_PAGE: i64 = 4096;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The Execution an Archive Held, Whether This Import Stored It or Found It Already Stored, and the Artifacts the
/// Host Republishes Into Its Native Files, Copied From the Same Archive.
pub struct Imported<R> {
    pub execution: String,
    /// The Seal Time to Apply Once the Caller Has Restored the Artifacts and Notes; None When the Sealed Copy Was Already Here.
    pub seal: Option<Timestamp>,
    pub artifacts: Vec<ImportedArtifact>,
    pub notes: Vec<OperatorNote>,
    archive: ZipArchive<R>,
}

/// A Stream's Arrow Member as the Catalog Lists It.
struct StreamMember {
    name: String,
    path: String,
    size: u64,
    sha256: Vec<u8>,
}

/// Consecutive Samples Gathered Across Exported Batches, Admitted Together.
#[derive(Default)]
struct Run {
    first: u64,
    times: Vec<i64>,
    values: Vec<ArrayRef>,
}

/// An Imported Artifact's Stored Record and Its File's Member, With the Length and SHA-256 Its Catalog Lists.
#[derive(Clone, Debug)]
pub struct ImportedArtifact {
    pub stored: StoredArtifact,
    pub length: u64,
    pub sha256: Vec<u8>,
    member: String,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    /// Store the Sealed Execution an Evidence Archive Holds, Exactly as the Host That Ran It Sealed It.
    ///
    /// The archive's catalog names the execution, its evidence, streams, artifacts and notes; each member is checked
    /// against the size and SHA-256 the catalog lists as it is read. The execution keeps its identity, origin,
    /// evidence, samples, outcome and seal time; this store seals its own copy and records the running host and its
    /// seal as provenance. Importing the same sealed execution again changes nothing.
    ///
    /// A new copy stays an interrupted import until the caller restores its artifacts and notes and seals it with
    /// [`Imported::seal`], so a failure before then never leaves a partial copy that reads as sealed.
    pub async fn import_execution<R: Read + Seek>(&self, archive: R, imported_at: Timestamp) -> Result<Imported<R>> {
        let mut archive = ZipArchive::new(archive)?;
        let directory = self.scratch()?;
        let path = directory.path().join(CATALOG);
        std::io::copy(
            &mut archive.by_name(CATALOG).map_err(|_| refused("Select an Evidence Archive With Its Catalog"))?,
            &mut std::fs::File::create(&path)?,
        )?;
        let catalog = crate::archive::open(&path)?;
        let (subject, identifier): (String, String) =
            catalog.query_row("SELECT subject,identifier FROM archive", [], |row| Ok((row.get(0)?, row.get(1)?)))?;
        if subject != "execution" {
            return Err(refused("Select an Execution's Evidence Archive, Not a Cycle's"));
        }
        let (payload, seal, host, case, label): (Vec<u8>, Vec<u8>, String, String, String) =
            catalog.query_row("SELECT execution,seal,host,case_id,label FROM executions WHERE id=?1", [&identifier], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
            })?;
        let sealed = Execution::decode(payload.as_slice())?;
        let sealed_at = sealed.sealed_at.ok_or_else(|| refused("Select an Archive of a Sealed Execution"))?;
        let outcome = sealed.outcome.clone().ok_or_else(|| refused("Select an Archive Holding the Execution's Outcome"))?;
        let termination = Termination::try_from(sealed.termination).map_err(|_| refused("Select an Archive With a Known Termination"))?;
        let artifacts = artifacts(&catalog, &identifier)?;
        let notes = notes(&catalog, &identifier)?;
        match self.cut(&identifier) {
            Err(Error::NotFound(_)) => {}
            Err(error) => return Err(error),
            Ok(cut) => {
                let stored = cut.execution.provenance.as_ref().map_or(cut.seal.as_slice(), |provenance| provenance.seal.as_slice());
                if cut.state == ExecutionState::Sealed && stored == seal.as_slice() {
                    return Ok(Imported {
                        execution: identifier,
                        seal: None,
                        artifacts,
                        notes,
                        archive,
                    });
                }
                tracing::warn!(execution = %identifier, "Import Execution: Stored With Different Evidence");
                return Err(Error::Conflict(
                    "Import Execution: The Execution Is Already Stored With Different Evidence; Delete It Before Importing This Archive"
                        .into(),
                ));
            }
        }
        let provenance = Provenance {
            host,
            seal,
            imported_at: Some(imported_at),
        };
        let admitted = Execution {
            outcome: None,
            termination: Termination::Unspecified as i32,
            sealed_at: None,
            provenance: Some(provenance),
            ..sealed
        };
        self.bind_executions([(&admitted, case.as_str(), label.as_str())])?;
        let streams = streams(&catalog, &identifier)?;
        let names = streams.iter().map(|stream| stream.name.clone()).collect::<Vec<_>>();
        self.open_streams(&identifier, &names)?;
        let mut after = 0i64;
        loop {
            let page = evidence(&catalog, &identifier, after)?;
            let Some(last) = page.last() else { break };
            after = i64::try_from(last.position).map_err(|_| refused("Select an Archive With Valid Positions"))?;
            self.append_all(&identifier, &page).await?;
        }
        for StreamMember { name, path, size, sha256 } in &streams {
            // The Member Is Copied to a Private File While It Is Hashed, So Its Batches Are Read One at a Time.
            let mut file = tempfile::tempfile_in(directory.path())?;
            let mut hashing = Hashing {
                output: &mut file,
                hash: Sha256::new(),
                size: 0,
            };
            std::io::copy(&mut archive.by_name(path)?, &mut hashing)?;
            let (copied, digest) = (hashing.size, hashing.hash.finalize());
            if copied != *size || digest.as_slice() != sha256.as_slice() {
                return Err(refused("Select an Undamaged Archive; a Member Differs From Its Catalog"));
            }
            file.rewind()?;
            let reader = FileReader::try_new(std::io::BufReader::new(file), None)?;
            let mut run = Run::default();
            for batch in reader {
                self.import_batch(&identifier, name, &batch?, &mut run).await?;
            }
            self.admit_run(&identifier, name, &mut run).await?;
        }
        self.close_streams(&identifier)?;
        self.close(&identifier, termination, outcome).await?;
        Ok(Imported {
            execution: identifier,
            seal: Some(sealed_at),
            artifacts,
            notes,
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

/// Each Stream's Name and Its Arrow Member's Path, Size and SHA-256.
fn streams(catalog: &Connection, execution: &str) -> Result<Vec<StreamMember>> {
    let mut query = catalog.prepare("SELECT stream,path,size,sha256 FROM files WHERE execution=?1 AND role='telemetry' ORDER BY path")?;
    let rows = query.query_map([execution], |row| {
        Ok(StreamMember {
            name: row.get(0)?,
            path: row.get(1)?,
            size: row.get::<_, i64>(2)? as u64,
            sha256: row.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// One Page of the Execution's Facts After a Position, in Position Order.
fn evidence(catalog: &Connection, execution: &str, after: i64) -> Result<Vec<Evidence>> {
    let mut query = catalog.prepare_cached(
        "SELECT position,kind,step,operation,attempt,source_ns,receipt_ns,payload FROM evidence WHERE execution=?1 AND position>?2 ORDER BY position LIMIT ?3",
    )?;
    let rows = query.query_map(params![execution, after, IMPORT_PAGE], |row| {
        Ok(Evidence {
            position: row.get::<_, i64>(0)? as u64,
            kind: row.get(1)?,
            step: row.get(2)?,
            operation: row.get(3)?,
            attempt: row.get(4)?,
            source_ns: row.get(5)?,
            receipt_ns: row.get(6)?,
            payload: row.get(7)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Each Artifact Whose File the Archive Carries, With Its Member as the Catalog Lists It.
fn artifacts(catalog: &Connection, execution: &str) -> Result<Vec<ImportedArtifact>> {
    let mut query = catalog
        .prepare("SELECT artifact,path,size,sha256 FROM files WHERE execution=?1 AND role='artifact' AND path IS NOT NULL ORDER BY path")?;
    let rows = query.query_map([execution], |row| {
        Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, String>(1)?, row.get::<_, i64>(2)?, row.get::<_, Vec<u8>>(3)?))
    })?;
    rows.map(|row| {
        let (stored, member, length, sha256) = row?;
        if sha256.len() != 32 {
            return Err(refused("Select an Evidence Archive With a Complete Catalog"));
        }
        Ok(ImportedArtifact {
            stored: StoredArtifact::decode(stored.as_slice())?,
            length: length as u64,
            sha256,
            member,
        })
    })
    .collect()
}

/// The Operators' Notes on the Execution.
fn notes(catalog: &Connection, execution: &str) -> Result<Vec<OperatorNote>> {
    let mut query = catalog.prepare("SELECT note FROM notes WHERE execution=?1 ORDER BY id")?;
    let rows = query.query_map([execution], |row| row.get::<_, Vec<u8>>(0))?;
    rows.map(|note| Ok(OperatorNote::decode(note?.as_slice())?)).collect()
}

/// A Writer That Hashes and Counts What Passes Through.
struct Hashing<'a, W> {
    output: &'a mut W,
    hash: Sha256,
    size: u64,
}

impl<W: Write> Write for Hashing<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let written = self.output.write(bytes)?;
        self.hash.update(&bytes[..written]);
        self.size += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.output.flush()
    }
}

/* === Tests === */
