/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Evidence Archives: One SQLite Catalog Beside Standard Arrow Files, the Report and the Original Files

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek, Write};
use std::num::NonZeroUsize;
use std::path::Path;

// Third Party Imports
use harmos_protocol::model::{Declarations, FileReference};
use prost::Message;
use prost_reflect::{DynamicMessage, MapKey, ReflectMessage, Value};
use rayon::prelude::*;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

// Local Imports
use crate::content::{ArchivedContent, StoredArtifact};
use crate::persisted::Scope;
use crate::{Error, Evidence, Execution, Result, Store};
use dokime_protocol::host::CycleSummary;
use dokime_protocol::host::evidence::{LogsAppendRequest, RecordsAppendRequest};
use dokime_protocol::model::{CaptureGap, CaptureGapReason, Severity, origin};

/* === Constants === */

/// The Archive Member Holding the Catalog, Always at the Archive's Root and Always Written Last.
pub const CATALOG: &str = "evidence.sqlite3";

/// The Catalog Layout's Version; Readers Refuse Any Other.
pub const FORMAT: i64 = 2;

/// Evidence Rows Read, Projected and Inserted per Page, So Export Memory Stays Flat Over Any Run Length.
const PAGE: usize = 4096;

/// Every Archive Holds the Same Tables; an Execution Archive Has One Execution, a Cycle Archive Each of Its Own.
const SCHEMA: &str = "
CREATE TABLE archive(format INTEGER NOT NULL, subject TEXT NOT NULL, identifier TEXT NOT NULL, cycle BLOB);
CREATE TABLE executions(id TEXT PRIMARY KEY, ordinal INTEGER NOT NULL, directory TEXT NOT NULL, case_id TEXT NOT NULL,
  label TEXT NOT NULL, source TEXT NOT NULL, host TEXT NOT NULL, seal BLOB NOT NULL, sealed_at TEXT,
  termination INTEGER NOT NULL, result BLOB NOT NULL, types BLOB NOT NULL, execution BLOB NOT NULL);
CREATE TABLE schemas(execution TEXT NOT NULL, kind TEXT NOT NULL, name TEXT NOT NULL, version INTEGER NOT NULL, message TEXT NOT NULL,
  PRIMARY KEY(execution, kind, name));
CREATE TABLE evidence(execution TEXT NOT NULL, position INTEGER NOT NULL, kind TEXT NOT NULL, step TEXT NOT NULL,
  operation TEXT NOT NULL, attempt INTEGER NOT NULL, source_ns INTEGER NOT NULL, receipt_ns INTEGER NOT NULL,
  record_type TEXT, recorded_ns INTEGER, value TEXT, severity TEXT, detail TEXT, payload BLOB NOT NULL,
  PRIMARY KEY(execution, position)) WITHOUT ROWID;
CREATE INDEX evidence_records ON evidence(execution, record_type, position) WHERE record_type IS NOT NULL;
CREATE VIEW records AS SELECT execution, position, step, record_type, COALESCE(recorded_ns, source_ns) AS source_ns, receipt_ns,
  value, payload FROM evidence WHERE record_type IS NOT NULL;
CREATE VIEW logs AS SELECT execution, position, severity, detail AS message, source_ns FROM evidence WHERE kind = 'log';
CREATE VIEW issues AS SELECT execution, position, kind, detail FROM evidence WHERE kind <> 'log' AND detail IS NOT NULL;
CREATE VIEW steps AS SELECT execution, step, operation, attempt,
  MIN(CASE WHEN kind = 'step:start' THEN receipt_ns END) AS started_ns, MAX(CASE WHEN kind = 'step:end' THEN receipt_ns END) AS ended_ns,
  MAX(kind = 'step:failure') AS failed FROM evidence WHERE kind IN ('step:start', 'step:end', 'step:failure')
  GROUP BY execution, step, operation, attempt;
CREATE TABLE files(path TEXT UNIQUE, execution TEXT, role TEXT NOT NULL, stream TEXT, media_type TEXT NOT NULL,
  size INTEGER NOT NULL, sha256 BLOB NOT NULL, metadata BLOB, artifact BLOB, reference BLOB);
CREATE TABLE notes(id TEXT PRIMARY KEY, execution TEXT, message TEXT NOT NULL, note BLOB NOT NULL);
";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The Catalog Under Construction: a Private SQLite File Written in One Transaction, Then Copied Into the Archive.
struct Catalog {
    directory: tempfile::TempDir,
    connection: Connection,
}

/// One Physical Member the Catalog Lists.
struct Member<'a> {
    path: Option<&'a str>,
    execution: Option<&'a str>,
    role: &'a str,
    stream: Option<&'a str>,
    media_type: &'a str,
    size: u64,
    sha256: &'a [u8],
    artifact: Option<&'a StoredArtifact>,
    reference: Option<&'a FileReference>,
}

/// One Fact's Readable Columns Beside Its Raw Payload; Kinds Without a Readable Form Leave Them Empty.
#[derive(Default)]
struct Readable {
    record_type: Option<String>,
    recorded_ns: Option<i64>,
    value: Option<String>,
    severity: Option<String>,
    detail: Option<String>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Catalog {
    fn create(store: &Store, subject: &str, identifier: &str, cycle: Option<&CycleSummary>) -> Result<Self> {
        let directory = store.scratch()?;
        let connection = Connection::open(directory.path().join(CATALOG))?;
        // A Private File Written Once: No Journal, No Sync, One Transaction.
        connection.execute_batch("PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF; PRAGMA cache_size=-16384;")?;
        connection.execute_batch(SCHEMA)?;
        connection.execute_batch("BEGIN")?;
        connection.execute(
            "INSERT INTO archive(format,subject,identifier,cycle) VALUES (?1,?2,?3,?4)",
            params![FORMAT, subject, identifier, cycle.map(Message::encode_to_vec)],
        )?;
        Ok(Self { directory, connection })
    }

    fn member(&self, member: Member<'_>) -> Result<()> {
        self.connection
            .prepare_cached(
                "INSERT INTO files(path,execution,role,stream,media_type,size,sha256,metadata,artifact,reference) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            )?
            .execute(params![
                member.path,
                member.execution,
                member.role,
                member.stream,
                member.media_type,
                sql(member.size)?,
                member.sha256,
                member.artifact.and_then(|stored| stored.artifact.as_ref()).map(Message::encode_to_vec),
                member.artifact.map(Message::encode_to_vec),
                member.reference.map(Message::encode_to_vec),
            ])?;
        Ok(())
    }

    /// Commit and Close the Catalog, Then Store It as the Archive's Last Member.
    fn finish<W: Write + Seek>(self, archive: &mut ZipWriter<W>) -> Result<()> {
        // Statistics Let Readers Page One Record Type Through Its Index Rather Than Scanning Every Fact.
        self.connection.execute_batch("COMMIT; ANALYZE;")?;
        self.connection.close().map_err(|(_, source)| source)?;
        archive.start_file(CATALOG, options())?;
        std::io::copy(&mut std::fs::File::open(self.directory.path().join(CATALOG))?, archive)?;
        Ok(())
    }
}

impl Store {
    /// Write a Sealed Cycle's Archive: Each Execution's Members Under Its Own Folder and One Catalog for All of Them.
    pub fn write_cycle_archive(
        &self, summary: CycleSummary, page: NonZeroUsize, output: &mut impl Write, contents: &mut HashMap<String, ArchivedContent>,
        mut content: ArchivedContent,
    ) -> Result<()> {
        let cycle = summary.cycle_id.clone();
        let catalog = Catalog::create(self, "cycle", &cycle, Some(&summary))?;
        let mut archive = ZipWriter::new_stream(output);
        let count: i64 = self.reader()?.query_row("SELECT COUNT(*) FROM executions WHERE cycle=?1", [&cycle], |row| row.get(0))?;
        let width = count.to_string().len().max(2);
        let mut used = HashSet::new();
        let mut after = 0i64;
        let mut ordinal = 0usize;
        loop {
            let ids = {
                let connection = self.reader()?;
                let mut query =
                    connection.prepare("SELECT rowid,id FROM executions WHERE cycle=?1 AND rowid>?2 ORDER BY rowid LIMIT ?3")?;
                query
                    .query_map(params![cycle, after, page.get() as i64], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
            if ids.is_empty() {
                break;
            }
            for (rowid, id) in ids {
                after = rowid;
                ordinal += 1;
                let content = contents.remove(&id).unwrap_or_default();
                let label = content.template_label.clone().unwrap_or_else(|| id.clone());
                let directory = format!("executions/{ordinal:0width$} {}/", portable(&label));
                self.write_execution_members(&id, ordinal, &directory, content, &catalog, &mut archive, &mut used)?;
            }
        }
        let owner = Scope::Cycle(&cycle).identifier()?;
        write_files(&mut archive, &catalog, "", None, owner.as_str(), std::mem::take(&mut content.files), &content.artifacts, &mut used)?;
        insert_notes(&catalog, None, &content.notes)?;
        if let Some(mut report) = content.report {
            write_report(&mut archive, &catalog, "", None, &mut report)?;
        }
        catalog.finish(&mut archive)?;
        archive.finish()?;
        Ok(())
    }

    /// Write a Sealed Execution's Archive: Its Members at the Root and Its Catalog.
    pub fn write_execution_archive(&self, execution: &str, output: &mut impl Write, content: ArchivedContent) -> Result<()> {
        let catalog = Catalog::create(self, "execution", execution, None)?;
        let mut archive = ZipWriter::new_stream(output);
        self.write_execution_members(execution, 1, "", content, &catalog, &mut archive, &mut HashSet::new())?;
        catalog.finish(&mut archive)?;
        archive.finish()?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn write_execution_members<W: Write + Seek>(
        &self, execution: &str, ordinal: usize, directory: &str, mut content: ArchivedContent, catalog: &Catalog,
        archive: &mut ZipWriter<W>, used: &mut HashSet<String>,
    ) -> Result<()> {
        let (state, payload, seal, case, label, through): (i32, Vec<u8>, Vec<u8>, String, String, i64) = self.reader()?.query_row(
            "SELECT state,payload,seal,case_id,label,through FROM executions WHERE id=?1",
            [execution],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?)),
        )?;
        if state != 2 || !self.verify_seal(execution, &payload, &seal)? {
            return Err(Error::Invalid("Download Evidence: Select a Valid Sealed Execution".into()));
        }
        let stored = Execution::decode(payload.as_slice())?;
        // An Imported Execution Keeps the Host That Ran It and That Host's Seal.
        let (host, seal) = match &stored.provenance {
            Some(provenance) => (provenance.host.clone(), provenance.seal.clone()),
            None => (content.host.clone(), seal),
        };
        let source = match stored.origin.as_ref().and_then(|origin| origin.kind.as_ref()) {
            Some(origin::Kind::PluginRun(run)) => run.plugin.clone(),
            _ => "import".into(),
        };
        catalog.connection.execute(
            "INSERT INTO executions(id,ordinal,directory,case_id,label,source,host,seal,sealed_at,termination,result,types,execution) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![
                execution,
                ordinal as i64,
                directory,
                case,
                label,
                source,
                host,
                seal,
                stored.sealed_at.as_ref().map(ToString::to_string),
                stored.termination,
                content.result.encode_to_vec(),
                Declarations::decode(stored.catalog.as_slice())?.types.unwrap_or_default().encode_to_vec(),
                payload
            ],
        )?;
        let schemas = crate::frozen_schemas(&stored.catalog)?;
        for record in &schemas.records {
            catalog.connection.execute(
                "INSERT INTO schemas(execution,kind,name,version,message) VALUES (?1,'record',?2,?3,?4)",
                params![execution, record.record_type, record.schema_version, record.message_name],
            )?;
        }
        for stream in &schemas.streams {
            catalog.connection.execute(
                "INSERT INTO schemas(execution,kind,name,version,message) VALUES (?1,'stream',?2,?3,?4)",
                params![execution, stream.stream, stream.schema_version, stream.message_name],
            )?;
        }
        self.write_evidence(execution, &stored, through, catalog)?;
        for (index, stream) in self.stream_names(execution)?.into_iter().enumerate() {
            let path = unique(&format!("{directory}telemetry/{:03} {}.arrow", index + 1, portable(&stream)), used)?;
            let (size, sha256) = self.write_stream(archive, &path, execution, &stream)?;
            catalog.member(Member {
                path: Some(&path),
                execution: Some(execution),
                role: "telemetry",
                stream: Some(&stream),
                media_type: "application/vnd.apache.arrow.file",
                size,
                sha256: &sha256,
                artifact: None,
                reference: None,
            })?;
        }
        let owner = Scope::Execution(execution).identifier()?;
        write_files(
            archive,
            catalog,
            directory,
            Some(execution),
            owner.as_str(),
            std::mem::take(&mut content.files),
            &content.artifacts,
            used,
        )?;
        insert_notes(catalog, Some(execution), &content.notes)?;
        if let Some(mut report) = content.report {
            write_report(archive, catalog, directory, Some(execution), &mut report)?;
        }
        Ok(())
    }

    /// Copy Every Fact Through the Execution's Sealed Frontier, One Page at a Time, Projecting Each Page on Every Core.
    fn write_evidence(&self, execution: &str, stored: &Execution, through: i64, catalog: &Catalog) -> Result<()> {
        let rows = record_rows(&stored.catalog)?;
        let connection = self.reader()?;
        let mut after = 0u64;
        loop {
            let selection = crate::records::Selection {
                limit: Some(PAGE),
                after,
                ..crate::records::Selection::all(execution, u64::try_from(through).unwrap_or_default())
            };
            let page = crate::records::read(&connection, &selection)?;
            let Some(last) = page.last() else { break };
            after = last.position;
            let readable = page.par_iter().map(|evidence| readable(evidence, &rows)).collect::<Result<Vec<_>>>()?;
            let mut facts = catalog.connection.prepare_cached(
                "INSERT INTO evidence(execution,position,kind,step,operation,attempt,source_ns,receipt_ns,record_type,recorded_ns,value,severity,detail,payload) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
            )?;
            for (evidence, readable) in page.iter().zip(readable) {
                facts.execute(params![
                    execution,
                    sql(evidence.position)?,
                    evidence.kind,
                    evidence.step,
                    evidence.operation,
                    evidence.attempt,
                    evidence.source_ns,
                    evidence.receipt_ns,
                    readable.record_type,
                    readable.recorded_ns,
                    readable.value,
                    readable.severity,
                    readable.detail,
                    evidence.payload
                ])?;
            }
            if page.len() < PAGE {
                break;
            }
        }
        Ok(())
    }

    /// Write One Stream's Samples Straight Into Its Archive Member as an Arrow File in Dokime's Sample Layout.
    fn write_stream<W: Write + Seek>(
        &self, archive: &mut ZipWriter<W>, member: &str, execution: &str, stream: &str,
    ) -> Result<(u64, Vec<u8>)> {
        // Batches Are Already zstd Compressed, So the Member Is Stored.
        archive.start_file(member, options().compression_method(CompressionMethod::Stored))?;
        let mut export = None::<crate::ipc::Export<&mut ZipWriter<W>>>;
        let selection = crate::BatchSelection {
            execution,
            stream,
            after: 0,
            through: i64::MAX as u64,
            start_ns: i64::MIN,
            end_ns: i64::MAX,
        };
        let mut output = Some(archive);
        self.read_batches(selection, &[], |batch| {
            let export = match &mut export {
                Some(export) => export,
                None => export.insert(crate::ipc::Export::new(output.take().unwrap(), batch.schema())?),
            };
            export.write(&batch)?;
            Ok(true)
        })?;
        let export = match export {
            Some(export) => export,
            None => crate::ipc::Export::new(output.take().unwrap(), self.codec(&*self.reader()?, execution, stream)?.schema.clone())?,
        };
        let (size, sha256) = export.finish()?;
        Ok((size, sha256.to_vec()))
    }
}

/* === Public Functions === */

/// Open an Archive's Catalog, Refusing Any Other Layout.
pub(crate) fn open(path: &Path) -> Result<Connection> {
    let connection = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let format: Option<i64> = connection.query_row("SELECT format FROM archive", [], |row| row.get(0)).optional().ok().flatten();
    if format != Some(FORMAT) {
        return Err(Error::Invalid(format!(
            "Open Evidence: Select an Archive in Catalog Format {FORMAT}; Export This One Again From Its Host"
        )));
    }
    Ok(connection)
}

/// A Name Safe in Every File System: Separators and Reserved Characters Become `-`.
pub(crate) fn portable(name: &str) -> String {
    name.chars().map(|character| if u32::from(character) < 32 || "<>:\"/\\|?*".contains(character) { '-' } else { character }).collect()
}

/* === Private Functions === */

/// Every Member Carries the Same Fixed Time, So the Same Evidence Always Archives to the Same Bytes.
fn options() -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).unix_permissions(0o644)
}

/// Each Record Kind's Frozen Row Type, Resolved Once per Execution.
fn record_rows(catalog: &[u8]) -> Result<HashMap<String, prost_reflect::MessageDescriptor>> {
    let catalog = crate::FrozenCatalog::decode(catalog)?;
    let types =
        catalog.pool.transpose().map_err(|source| Error::Invalid(format!("Export Records: Restore Their Frozen Types: {source}")))?;
    let mut rows = HashMap::new();
    for record in catalog.schemas.records {
        let descriptor = types
            .as_ref()
            .and_then(|pool| pool.get_message_by_name(&record.message_name))
            .ok_or(Error::Data("Export Records: Restore Their Frozen Row Descriptor"))?;
        rows.entry(record.record_type).or_insert(descriptor);
    }
    Ok(rows)
}

/// The Readable Columns of a Fact: Records, Logs and Issues; Every Other Kind Keeps Only Its Raw Payload.
fn readable(evidence: &Evidence, rows: &HashMap<String, prost_reflect::MessageDescriptor>) -> Result<Readable> {
    Ok(match evidence.kind.as_str() {
        kind if kind.starts_with("record:") => {
            let record = RecordsAppendRequest::decode(evidence.payload.as_slice())?;
            // A Record Kind Without a Frozen Contract Keeps Only Its Raw Payload.
            let value = match rows.get(&record.kind) {
                Some(descriptor) => project(&DynamicMessage::decode(descriptor.clone(), record.payload.as_slice())?),
                None => serde_json::Value::Null,
            };
            // A Record Carries Its Source Time, or the Host Timed It at Admission.
            Readable {
                record_type: Some(record.kind),
                recorded_ns: record.source_at.map(|at| at.seconds * 1_000_000_000 + i64::from(at.nanos)),
                value: Some(serde_json::to_string(&value)?),
                ..Readable::default()
            }
        }
        "log" => {
            let log = LogsAppendRequest::decode(evidence.payload.as_slice())?;
            Readable {
                severity: Some(
                    Severity::try_from(log.severity).unwrap_or_default().as_str_name().trim_start_matches("SEVERITY_").to_ascii_lowercase(),
                ),
                detail: Some(log.message),
                ..Readable::default()
            }
        }
        "capture:gap" => {
            let gap = CaptureGap::decode(evidence.payload.as_slice())?;
            let reason = CaptureGapReason::try_from(gap.reason).unwrap_or_default().as_str_name();
            Readable {
                detail: Some(format!("{} at byte {}: {reason}", gap.path, gap.offset)),
                ..Readable::default()
            }
        }
        "streams:gap" | "execution:failure" | "streams:failure" | "cleanup:failure" => Readable {
            detail: Some(
                String::from_utf8(evidence.payload.clone())
                    .map_err(|source| Error::Invalid(format!("Export Issues: Restore Their UTF-8 Detail: {source}")))?,
            ),
            ..Readable::default()
        },
        _ => Readable::default(),
    })
}

/// Write Each Artifact Under Its Output Path in artifacts/, or media/ for Pictures and Recordings, and Any Other
/// Published File Under Its Item in artifacts/; an Artifact Whose Bytes Never Arrived Is Listed Without a Path.
#[allow(clippy::too_many_arguments)]
fn write_files<W: Write + Seek>(
    archive: &mut ZipWriter<W>, catalog: &Catalog, directory: &str, execution: Option<&str>, owner: &str,
    mut files: Vec<crate::ArchivedNativeFile>, artifacts: &[Vec<u8>], used: &mut HashSet<String>,
) -> Result<()> {
    files.sort_by_cached_key(|file| file.reference.encode_to_vec());
    let mut artifacts =
        artifacts.iter().map(|bytes| StoredArtifact::decode(bytes.as_slice())).collect::<std::result::Result<Vec<_>, _>>()?;
    artifacts.sort_by_cached_key(Message::encode_to_vec);
    let mut written = HashSet::new();
    for mut file in files {
        let reference = &file.reference;
        let metadata = reference.metadata.as_ref().ok_or(Error::Data("Export Native File: Restore Its Metadata"))?;
        let stored = artifacts.iter().find(|entry| {
            entry.artifact.as_ref().is_some_and(|artifact| artifact.upload_id == metadata.id && !written.contains(&artifact.artifact_id))
        });
        let shared = execution.is_some()
            && metadata.scope.as_deref().is_some_and(|scope| scope.starts_with("root/"))
            && stored.and_then(|entry| entry.request.as_ref()?.file.as_ref()) == Some(reference);
        if metadata.scope.as_deref() != Some(owner) && !shared {
            return Err(Error::Data("Export Native File: Select the Owner's Own File Reference"));
        }
        let artifact = stored.and_then(|stored| stored.artifact.as_ref());
        let (folder, name) = match artifact {
            Some(artifact) if !artifact.filename.is_empty() => {
                let media = artifact
                    .content_type
                    .as_deref()
                    .is_some_and(|kind| ["image/", "audio/", "video/"].iter().any(|prefix| kind.starts_with(prefix)));
                (if media { "media" } else { "artifacts" }, artifact.filename.clone())
            }
            _ => ("artifacts", file_name(&metadata.id, &metadata.media_type)),
        };
        let path = unique(&format!("{directory}{folder}/{name}"), used)
            .or_else(|_| unique(&format!("{directory}{folder}/{}", hex(&Sha256::digest(reference.encode_to_vec()))), used))?;
        copy(archive, &path, file.source.as_mut(), reference.length, &reference.sha256)?;
        if let Some(artifact) = artifact {
            written.insert(artifact.artifact_id.clone());
        }
        catalog.member(Member {
            path: Some(&path),
            execution,
            role: if stored.is_some() { "artifact" } else { "file" },
            stream: None,
            media_type: &metadata.media_type,
            size: reference.length,
            sha256: &reference.sha256,
            artifact: stored,
            reference: Some(reference),
        })?;
    }
    for stored in &artifacts {
        let Some(artifact) = stored.artifact.as_ref().filter(|artifact| !written.contains(&artifact.artifact_id)) else { continue };
        catalog.member(Member {
            path: None,
            execution,
            role: "artifact",
            stream: None,
            media_type: artifact.content_type.as_deref().unwrap_or_default(),
            size: 0,
            sha256: &[],
            artifact: Some(stored),
            reference: None,
        })?;
    }
    Ok(())
}

fn write_report<W: Write + Seek>(
    archive: &mut ZipWriter<W>, catalog: &Catalog, directory: &str, execution: Option<&str>, report: &mut crate::ArchivedNativeFile,
) -> Result<()> {
    let path = format!("{directory}report.html");
    copy(archive, &path, report.source.as_mut(), report.reference.length, &report.reference.sha256)?;
    catalog.member(Member {
        path: Some(&path),
        execution,
        role: "report",
        stream: None,
        media_type: "text/html",
        size: report.reference.length,
        sha256: &report.reference.sha256,
        artifact: None,
        reference: Some(&report.reference),
    })
}

fn insert_notes(catalog: &Catalog, execution: Option<&str>, notes: &[dokime_protocol::host::evidence::OperatorNote]) -> Result<()> {
    for note in notes {
        catalog.connection.execute(
            "INSERT INTO notes(id,execution,message,note) VALUES (?1,?2,?3,?4)",
            params![note.note_id, execution, note.message, note.encode_to_vec()],
        )?;
    }
    Ok(())
}

/// Copy a Native File Into Its Member, Refusing Bytes That Differ From Its Retained Reference.
fn copy<W: Write + Seek>(archive: &mut ZipWriter<W>, member: &str, input: &mut dyn Read, length: u64, sha256: &[u8]) -> Result<()> {
    // Native Files Keep Their Own Encoding; Recompressing Them Only Costs Time.
    archive.start_file(member, options().compression_method(CompressionMethod::Stored))?;
    let mut hash = Sha256::new();
    let mut size = 0u64;
    let mut buffer = vec![0u8; crate::CONTENT_CHUNK_BYTES];
    loop {
        let read = input.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        size += read as u64;
        hash.update(&buffer[..read]);
        archive.write_all(&buffer[..read])?;
    }
    if size != length || hash.finalize().as_slice() != sha256 {
        return Err(Error::Data("Export Native File: Restore Bytes Matching Its Retained Reference"));
    }
    Ok(())
}

/// A File's Item Named With the Extension Its Media Type Implies, Unless It Already Carries an Extension.
fn file_name(item: &str, media_type: &str) -> String {
    let extension = match media_type.split(';').next().unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "text/plain" => "txt",
        "text/csv" => "csv",
        "text/html" => "html",
        "text/markdown" => "md",
        "application/json" => "json",
        "application/xml" | "text/xml" => "xml",
        "application/zip" => "zip",
        "application/pdf" => "pdf",
        "application/x-protobuf" | "application/protobuf" => "pb",
        "application/vnd.apache.arrow.file" => "arrow",
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "audio/webm" | "video/webm" => "webm",
        "audio/wav" | "audio/x-wav" => "wav",
        "video/mp4" => "mp4",
        _ => "",
    };
    let last = item.rsplit('/').next().unwrap_or(item);
    if extension.is_empty() || last.rsplit_once('.').is_some_and(|(stem, current)| !stem.is_empty() && !current.is_empty()) {
        item.to_owned()
    } else {
        format!("{item}.{extension}")
    }
}

/// A Valid Member Path Not Yet Written; a Repeated Name Gains " (2)", " (3)" … Before Its Extension.
fn unique(path: &str, used: &mut HashSet<String>) -> Result<String> {
    crate::content_name::validate_member_path(path)?;
    let (stem, extension) = match path.rsplit_once('.') {
        Some((stem, extension)) if !stem.ends_with('/') && !extension.contains('/') => (stem, format!(".{extension}")),
        _ => (path, String::new()),
    };
    let mut candidate = path.to_owned();
    let mut index = 2;
    while !used.insert(candidate.clone()) {
        candidate = format!("{stem} ({index}){extension}");
        index += 1;
    }
    Ok(candidate)
}

/// A Message as JSON With Its Field Names; 64-Bit Integers Stay Exact and Non-Finite Floats Become Text.
fn project(message: &DynamicMessage) -> serde_json::Value {
    let mut object = BTreeMap::<String, serde_json::Value>::new();
    for field in message.descriptor().fields() {
        if field.supports_presence() && !message.has_field(&field) {
            continue;
        }
        object.insert(field.name().into(), project_value(&message.get_field(&field)));
    }
    serde_json::Value::Object(object.into_iter().collect())
}

fn project_value(value: &Value) -> serde_json::Value {
    match value {
        Value::Bool(value) => serde_json::json!(value),
        Value::I32(value) => serde_json::json!(value),
        Value::I64(value) => serde_json::json!(value),
        Value::U32(value) => serde_json::json!(value),
        Value::U64(value) => serde_json::json!(value),
        Value::F32(value) if value.is_finite() => serde_json::json!(value),
        Value::F32(value) => serde_json::json!(value.to_string()),
        Value::F64(value) if value.is_finite() => serde_json::json!(value),
        Value::F64(value) => serde_json::json!(value.to_string()),
        Value::String(value) => serde_json::json!(value),
        Value::Bytes(value) => serde_json::json!(value.as_ref()),
        Value::EnumNumber(value) => serde_json::json!(value),
        Value::Message(value) => project(value),
        Value::List(values) => serde_json::Value::Array(values.iter().map(project_value).collect()),
        Value::Map(values) => serde_json::Value::Object(
            values
                .iter()
                .map(|(key, value)| {
                    let key = match key {
                        MapKey::Bool(value) => value.to_string(),
                        MapKey::I32(value) => value.to_string(),
                        MapKey::I64(value) => value.to_string(),
                        MapKey::U32(value) => value.to_string(),
                        MapKey::U64(value) => value.to_string(),
                        MapKey::String(value) => value.clone(),
                    };
                    (key, project_value(value))
                })
                .collect::<BTreeMap<_, _>>()
                .into_iter()
                .collect(),
        ),
    }
}

fn sql(value: u64) -> Result<i64> {
    i64::try_from(value).map_err(|_| Error::Data("Export Evidence: Restore Values Within SQLite's Integer Range"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;
    use dokime_protocol::model::{Metadata, RecordContract, RecordContracts};
    use harmos_protocol::model::Section;
    use prost_types::FileDescriptorSet;

    fn fact(kind: &str, payload: Vec<u8>) -> Evidence {
        Evidence {
            position: 1,
            kind: kind.into(),
            source_ns: 5,
            payload,
            ..Default::default()
        }
    }

    #[test]
    fn records_logs_and_issues_get_readable_columns_and_other_kinds_keep_raw_payloads() -> Result<()> {
        let contracts = RecordContracts {
            records: vec![RecordContract {
                metadata: Some(Metadata {
                    identifier: "reading".into(),
                    ..Default::default()
                }),
                message: "dokime.model.v1.Value".into(),
                ..Default::default()
            }],
        };
        let catalog = Declarations {
            types: Some(FileDescriptorSet::decode(dokime_protocol::descriptor_pool().encode_to_vec().as_slice())?),
            sections: vec![Section {
                r#type: "dokime.model.v1.RecordContracts".into(),
                payload: contracts.encode_to_vec(),
            }],
            ..Default::default()
        };
        let rows = record_rows(&catalog.encode_to_vec())?;
        let value = dokime_protocol::model::Value {
            kind: Some(dokime_protocol::model::value::Kind::UnsignedInteger(u64::MAX)),
        };
        let record = RecordsAppendRequest {
            kind: "reading".into(),
            payload: value.encode_to_vec(),
            source_at: Some(prost_types::Timestamp { seconds: 2, nanos: 3 }),
            ..Default::default()
        };
        let record = readable(&fact("record:reading", record.encode_to_vec()), &rows)?;
        assert_eq!((record.record_type.as_deref(), record.recorded_ns), (Some("reading"), Some(2_000_000_003)));
        assert_eq!(record.value.as_deref(), Some(r#"{"unsigned_integer":18446744073709551615}"#));
        let log = LogsAppendRequest {
            severity: Severity::Warning as i32,
            message: "hot".into(),
            ..Default::default()
        };
        let log = readable(&fact("log", log.encode_to_vec()), &rows)?;
        assert_eq!((log.severity.as_deref(), log.detail.as_deref()), (Some("warning"), Some("hot")));
        assert_eq!(readable(&fact("execution:failure", b"lost".to_vec()), &rows)?.detail.as_deref(), Some("lost"));
        let progress = readable(&fact("progress", vec![1, 2]), &rows)?;
        assert!(progress.record_type.is_none() && progress.value.is_none() && progress.severity.is_none() && progress.detail.is_none());
        Ok(())
    }

    #[test]
    fn members_keep_portable_unique_names_and_media_type_extensions() -> Result<()> {
        assert_eq!(portable("Temperature [°C] / A:B<C>D\\E|F?G*H\0"), "Temperature [°C] - A-B-C-D-E-F-G-H-");
        assert_eq!(file_name("growing/0193", "text/plain"), "growing/0193.txt");
        assert_eq!(file_name("device.log", "text/plain"), "device.log");
        assert_eq!(file_name("blob", "application/octet-stream"), "blob");
        let mut used = HashSet::new();
        assert_eq!(unique("artifacts/logs/a.log", &mut used)?, "artifacts/logs/a.log");
        assert_eq!(unique("artifacts/logs/a.log", &mut used)?, "artifacts/logs/a (2).log");
        assert!(unique("artifacts/../escape", &mut used).is_err());
        Ok(())
    }
}
