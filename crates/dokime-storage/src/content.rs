/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Retained Native Content Metadata

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::num::NonZeroUsize;
use std::path::Path;
use std::result;

// Third Party Imports
use harmos_protocol::model::{FileReference, Upload};
use prost::Message;
use prost_reflect::{DescriptorPool, DynamicMessage, MapKey, ReflectMessage, Value};
use prost_types::Timestamp;
use sha2::{Digest, Sha256};
use tempfile::TempPath;
use zip::{CompressionMethod, DateTime, System, ZipWriter, write::FullFileOptions};

// Local Imports
use crate::persisted::Scope;
use crate::{Error, Evidence, Execution, Report, Result, StatisticsRead, Store};
use dokime_protocol::host::CyclePhase;
use dokime_protocol::host::CycleSummary;
use dokime_protocol::host::content::ArtifactsCreateRequest;
use dokime_protocol::host::evidence::OperatorNote;
use dokime_protocol::host::evidence::RecordsAppendRequest;
use dokime_protocol::model::{ArtifactMetadata, MapValue, RecordContracts, origin};
use harmos_protocol::model::Declarations;

/* === Constants === */

pub const CONTENT_CHUNK_BYTES: usize = 64 * 1024;

/// The Archive Member Holding an Execution's Native Form, Relative to the Execution.
pub(crate) const NATIVE: &str = "native/execution.binpb";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Default)]
pub struct ArchivedContent {
    pub template_label: Option<String>,

    pub files: Vec<ArchivedNativeFile>,

    /// Original StoredArtifact protobuf bytes retained by the content owner.
    pub artifacts: Vec<Vec<u8>>,

    pub notes: Vec<OperatorNote>,

    pub report: Option<ArchivedNativeFile>,

    /// Published Reports of This Execution, Retained Natively Beside Their Files.
    pub reports: Vec<Report>,
    /// The Exporting Host's Identity and Display Name, Recorded as an Import's Provenance.
    pub host: String,
    pub host_label: String,
}

struct ArchivedExecution {
    execution: Execution,
    evidence: Vec<Evidence>,
    seal: Vec<u8>,
    case: String,
    label: String,
    reports: Vec<Report>,
    artifacts: Vec<StoredArtifact>,
    notes: Vec<OperatorNote>,
}

pub struct ArchivedNativeFile {
    pub reference: FileReference,
    pub path: TempPath,
}

/// A Sealed Execution's Lossless Native Form, Which `native/execution.binpb` Carries So Another Host Can Import It.
#[derive(Clone, PartialEq, Message)]
pub(crate) struct NativeExecution {
    /// The Stored Execution Value, Outcome and Seal Time Included.
    #[prost(bytes = "vec", tag = "1")]
    pub execution: Vec<u8>,
    /// The Seal the Running Host Computed.
    #[prost(bytes = "vec", tag = "2")]
    pub seal: Vec<u8>,
    #[prost(message, repeated, tag = "3")]
    pub evidence: Vec<Evidence>,
    #[prost(string, tag = "4")]
    pub case: String,
    #[prost(string, tag = "5")]
    pub label: String,
    #[prost(message, repeated, tag = "6")]
    pub streams: Vec<NativeStream>,
    /// The Host That Ran the Execution and Its Display Name.
    #[prost(string, tag = "7")]
    pub host: String,
    #[prost(string, tag = "8")]
    pub host_label: String,
    #[prost(message, repeated, tag = "9")]
    pub artifacts: Vec<NativeArtifact>,
}

/// One Artifact's Stored Record and the Archive Member, Relative to the Execution, Holding Its File.
#[derive(Clone, PartialEq, Message)]
pub(crate) struct NativeArtifact {
    #[prost(bytes = "vec", tag = "1")]
    pub stored: Vec<u8>,
    #[prost(string, tag = "2")]
    pub member: String,
}

/// One Stream and the Archive Member, Relative to the Execution, Holding Its Samples.
#[derive(Clone, PartialEq, Message)]
pub(crate) struct NativeStream {
    #[prost(string, tag = "1")]
    pub name: String,
    #[prost(string, tag = "2")]
    pub member: String,
}

/// One Append-Only Artifact Record; a Growing Record Names Its Live Upload, a Complete One Its Published File.
#[derive(Clone, PartialEq, Message)]
pub struct StoredArtifact {
    #[prost(message, optional, tag = "1")]
    pub request: Option<ArtifactsCreateRequest>,

    #[prost(message, optional, tag = "2")]
    pub artifact: Option<ArtifactMetadata>,

    #[prost(message, optional, tag = "3")]
    pub upload: Option<Upload>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    pub fn has_incompatible_content(&self) -> Result<bool> {
        Ok(self.reader()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name IN ('content_objects','content_chunks'))",
            [],
            |row| row.get(0),
        )?)
    }
    pub fn write_cycle_archive(
        &self, mut summary: CycleSummary, page: NonZeroUsize, output: &mut impl Write, contents: &mut HashMap<String, ArchivedContent>,
        mut content: ArchivedContent,
    ) -> Result<()> {
        let cycle = summary.cycle_id.clone();
        let cycle = cycle.as_str();
        summary.sealed = true;
        summary.phase = CyclePhase::Sealed as i32;
        summary.report_file = None;
        summary.evidence_file = None;
        let timestamp = summary.updated_at.as_ref().ok_or(Error::Data("Export Cycle: Retry Its Seal to Establish Its Seal Timestamp"))?;
        let options = archive_options(timestamp)?;
        let mut archive = ZipWriter::new_stream(output);
        let mut entries = Vec::new();
        let count: i64 = self.lock()?.query_row("SELECT COUNT(*) FROM executions WHERE cycle=?1", [cycle], |row| row.get(0))?;
        let width = count.to_string().len().max(2);
        let mut after = 0i64;
        let mut index = 0usize;
        loop {
            let ids = {
                let connection = self.lock()?;
                let mut query =
                    connection.prepare("SELECT rowid,id FROM executions WHERE cycle=?1 AND rowid>?2 ORDER BY rowid LIMIT ?3")?;
                query
                    .query_map(rusqlite::params![cycle, after, page.get() as i64], |row| {
                        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                    })?
                    .collect::<result::Result<Vec<_>, _>>()?
            };
            if ids.is_empty() {
                break;
            }
            for (position, id) in ids {
                after = position;
                index += 1;
                let content = contents.remove(&id).unwrap_or_default();
                let label = content.template_label.as_deref().unwrap_or(&id);
                let prefix = format!("executions/{index:0width$} {}/", sanitize_label(label));
                let members = self.write_execution_members(&id, &mut archive, &prefix, content)?;
                entries.extend(members);
            }
        }
        content.notes.sort_by(|left, right| left.note_id.cmp(&right.note_id));
        content.artifacts.sort();
        let metadata = serde_json::json!({
            "cycle": project_message("dokime.host.v1.CycleSummary", &summary.encode_to_vec())?,
            "notes": content.notes.iter().map(|note| project_message("dokime.host.v1.evidence.OperatorNote", &note.encode_to_vec())).collect::<Result<Vec<_>>>()?,
            "artifacts": content.artifacts.iter().map(|bytes| artifact_projection(&StoredArtifact::decode(bytes.as_slice())?)).collect::<Result<Vec<_>>>()?,
        });
        write_entry(&mut archive, "data/cycle.json", options.clone(), &serde_json::to_vec_pretty(&metadata)?, &mut entries)?;
        write_native_files(
            &mut archive,
            "",
            Scope::Cycle(cycle).identifier()?.as_str(),
            content.files,
            &content.artifacts,
            options.clone(),
            &mut entries,
        )?;
        if let Some(report) = content.report {
            entries.push(write_file(
                &mut archive,
                "report.html",
                options.clone(),
                &report.path,
                report.reference.length,
                &report.reference.sha256,
            )?);
        }
        write_manifest(&mut archive, "manifest.json", options.clone(), &entries)?;
        archive.finish()?;
        Ok(())
    }

    pub fn write_execution_archive(&self, execution: &str, output: &mut impl Write, content: ArchivedContent) -> Result<()> {
        let mut archive = ZipWriter::new_stream(output);
        self.write_execution_members(execution, &mut archive, "", content)?;
        archive.finish()?;
        Ok(())
    }

    fn write_execution_members<W: Write + Seek>(
        &self, execution: &str, archive: &mut ZipWriter<W>, prefix: &str, mut content: ArchivedContent,
    ) -> Result<Vec<serde_json::Value>> {
        content.files.sort_by_cached_key(|file| file.reference.encode_to_vec());
        content.artifacts.sort();
        content.notes.sort_by(|left, right| left.note_id.cmp(&right.note_id));
        let metadata = self.execution_archive(execution, &content)?;
        let timestamp = metadata
            .execution
            .sealed_at
            .as_ref()
            .ok_or(Error::Data("Export Execution: Restore Its Seal Timestamp or Select a Fresh Storage Root"))?;
        let options = archive_options(timestamp)?;
        let mut entries = Vec::new();
        for (kind, value) in evidence_projection(&metadata)? {
            let bytes = serde_json::to_vec_pretty(&value)?;
            write_entry(archive, &format!("{prefix}data/{kind}.json"), options.clone(), &bytes, &mut entries)?;
        }
        let mut streams = Vec::new();
        for stream in self.stream_names(execution)? {
            let relative = format!("telemetry/{}.arrow", stream.replace('.', "-"));
            let member = format!("{prefix}{relative}");
            crate::content_name::validate_member_path(&member)?;
            entries.push(self.write_stream(archive, &member, options.clone(), execution, &stream)?);
            streams.push(NativeStream { name: stream, member: relative });
        }
        // An Imported Execution Keeps the Host That Ran It and That Host's Seal.
        let (host, host_label) = match &metadata.execution.provenance {
            Some(provenance) => (provenance.host.clone(), provenance.host_label.clone()),
            None => (content.host.clone(), content.host_label.clone()),
        };
        let artifacts = write_native_files(
            archive,
            prefix,
            Scope::Execution(execution).identifier()?.as_str(),
            content.files,
            &content.artifacts,
            options.clone(),
            &mut entries,
        )?;
        let native = NativeExecution {
            execution: metadata.execution.encode_to_vec(),
            seal: metadata.execution.provenance.as_ref().map_or_else(|| metadata.seal.clone(), |provenance| provenance.seal.clone()),
            evidence: metadata.evidence.clone(),
            case: metadata.case.clone(),
            label: metadata.label.clone(),
            streams,
            host,
            host_label,
            artifacts,
        };
        write_entry(archive, &format!("{prefix}{NATIVE}"), options.clone(), &native.encode_to_vec(), &mut entries)?;
        if let Some(report) = content.report {
            entries.push(write_file(
                archive,
                &format!("{prefix}report.html"),
                options.clone(),
                &report.path,
                report.reference.length,
                &report.reference.sha256,
            )?);
        }
        let member = format!("{prefix}manifest.json");
        let relative = entries
            .iter()
            .filter(|entry| entry["path"] != prefix)
            .cloned()
            .map(|mut entry| {
                entry["path"] = entry["path"].as_str().unwrap().strip_prefix(prefix).unwrap().into();
                entry
            })
            .collect::<Vec<_>>();
        let bytes = manifest_bytes(&relative)?;
        write_entry(archive, &member, options.clone(), &bytes, &mut entries)?;
        Ok(entries)
    }

    fn execution_archive(&self, execution: &str, content: &ArchivedContent) -> Result<ArchivedExecution> {
        let connection = self.reader()?;
        let (state, payload, seal, case, label): (i32, Vec<u8>, Vec<u8>, String, String) =
            connection.query_row("SELECT state,payload,seal,case_id,label FROM executions WHERE id=?1", [execution], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
            })?;
        if state != 2 || crate::store::digest(&connection, execution)? != seal {
            return Err(Error::Invalid("Download Evidence: Select a Valid Sealed Execution".into()));
        }
        let evidence = crate::records::read(&connection, &crate::records::Selection::all(execution, i64::MAX as u64))?;
        Ok(ArchivedExecution {
            execution: Execution::decode(payload.as_slice())?,
            evidence,
            seal,
            case,
            label,
            reports: content.reports.clone(),
            artifacts: content.artifacts.iter().map(|bytes| Ok(StoredArtifact::decode(bytes.as_slice())?)).collect::<Result<Vec<_>>>()?,
            notes: content.notes.clone(),
        })
    }
}

impl Store {
    /// Write One Stream's Samples as an Arrow File in Dokime's Sample Layout, Staged Beside the Database.
    fn write_stream<W: Write + Seek>(
        &self, archive: &mut ZipWriter<W>, member: &str, options: FullFileOptions<'static, 'static>, execution: &str, stream: &str,
    ) -> Result<serde_json::Value> {
        let root = self.database.parent().ok_or(Error::Data("select a valid storage root"))?;
        let path = root.join(format!("export-{}.arrow", uuid::Uuid::now_v7().simple()));
        let written = (|| {
            let mut writer = None::<crate::ipc::Writer>;
            let selection = crate::BatchSelection {
                execution,
                stream,
                after: 0,
                through: i64::MAX as u64,
                start_ns: i64::MIN,
                end_ns: i64::MAX,
            };
            self.read_batches(selection, &[], |batch| {
                let writer = match &mut writer {
                    Some(writer) => writer,
                    None => writer.insert(crate::ipc::Writer::create(&path, batch.schema())?),
                };
                let schema = batch.schema();
                writer.write(&crate::ipc::encode(&schema, &batch)?)?;
                Ok(true)
            })?;
            let mut writer = match writer {
                Some(writer) => writer,
                None => crate::ipc::Writer::create(&path, self.codec(&*self.reader()?, execution, stream)?.schema.clone())?,
            };
            writer.finish()
        })();
        let result = written.and_then(|(length, sha256)| write_file(archive, member, options, &path, length, &sha256));
        let _ = std::fs::remove_file(&path);
        result
    }
}

/* === Public Functions === */

/* === Private Functions === */

/// Writes Each Artifact Under Its Own Output Path in artifacts/, or media/ for Pictures and Recordings, and Any Other
/// Published File Under Its Item in files/,
/// With Every File's Native Reference Listed in data/files.json.
fn write_native_files<W: Write + Seek>(
    archive: &mut ZipWriter<W>, prefix: &str, owner: &str, mut files: Vec<ArchivedNativeFile>, artifacts: &[Vec<u8>],
    options: FullFileOptions<'static, 'static>, entries: &mut Vec<serde_json::Value>,
) -> Result<Vec<NativeArtifact>> {
    files.sort_by_cached_key(|file| file.reference.encode_to_vec());
    let artifacts = artifacts.iter().map(|bytes| StoredArtifact::decode(bytes.as_slice())).collect::<result::Result<Vec<_>, _>>()?;
    let mut used = std::collections::HashSet::new();
    let mut listed = Vec::new();
    let mut native = Vec::new();
    for file in files {
        let reference = &file.reference;
        let metadata = reference.metadata.as_ref().ok_or(Error::Data("Export Native File: Restore Its Metadata"))?;
        if metadata.scope.as_deref() != Some(owner) {
            return Err(Error::Data("Export Native File: Select the Owner's Own File Reference"));
        }
        let stored = artifacts.iter().find(|entry| entry.artifact.as_ref().is_some_and(|artifact| artifact.upload_id == metadata.id));
        let artifact = stored.and_then(|stored| stored.artifact.as_ref());
        // An Artifact Keeps Its Output Path, Under media/ When It Is a Picture or Recording; Any Other File Is Named by
        // Its Item With Its Media Type's Extension.
        let (directory, name) = match artifact {
            Some(artifact) if !artifact.filename.is_empty() => {
                let media = artifact
                    .content_type
                    .as_deref()
                    .is_some_and(|kind| ["image/", "audio/", "video/"].iter().any(|prefix| kind.starts_with(prefix)));
                (if media { "media" } else { "artifacts" }, artifact.filename.clone())
            }
            _ => ("files", file_name(&metadata.id, &metadata.media_type)),
        };
        let member = unique_member(&format!("{prefix}{directory}/{name}"), &mut used)
            .or_else(|_| unique_member(&format!("{prefix}{directory}/{}", hex(&Sha256::digest(reference.encode_to_vec()))), &mut used))?;
        entries.push(write_file(archive, &member, options.clone(), &file.path, file.reference.length, &file.reference.sha256)?);
        let relative = member.strip_prefix(prefix).unwrap_or(&member);
        if let Some(stored) = stored {
            native.push(NativeArtifact {
                stored: stored.encode_to_vec(),
                member: relative.to_owned(),
            });
        }
        listed.push(serde_json::json!({
            "path": member.strip_prefix(prefix).unwrap_or(&member),
            "artifact_id": artifact.map(|artifact| artifact.artifact_id.clone()),
            "reference": project_message("harmos.model.v1.FileReference", &reference.encode_to_vec())?,
        }));
    }
    if !listed.is_empty() {
        write_entry(archive, &format!("{prefix}data/files.json"), options, &serde_json::to_vec_pretty(&listed)?, entries)?;
    }
    Ok(native)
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
fn unique_member(path: &str, used: &mut std::collections::HashSet<String>) -> Result<String> {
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

fn write_file<W: Write + Seek>(
    archive: &mut ZipWriter<W>, member: &str, options: FullFileOptions<'static, 'static>, path: &Path, length: u64, sha256: &[u8],
) -> Result<serde_json::Value> {
    let mut input = File::open(path)?;
    // Native Files Keep Their Own Encoding; Recompressing zstd Telemetry Only Costs Time.
    archive.start_file(member, options.compression_method(CompressionMethod::Stored))?;
    let mut hash = Sha256::new();
    let mut size = 0u64;
    let mut buffer = [0u8; CONTENT_CHUNK_BYTES];
    loop {
        let length = input.read(&mut buffer)?;
        if length == 0 {
            break;
        }
        size += length as u64;
        hash.update(&buffer[..length]);
        archive.write_all(&buffer[..length])?;
    }
    let digest = hash.finalize();
    if size != length || digest.as_slice() != sha256 {
        return Err(Error::Data("Export Native File: Restore Bytes Matching Its Retained Reference"));
    }
    Ok(serde_json::json!({"path":member,"size":size,"sha256":hex(&digest)}))
}

fn write_entry<W: Write + Seek>(
    archive: &mut ZipWriter<W>, member: &str, options: FullFileOptions<'static, 'static>, bytes: &[u8],
    entries: &mut Vec<serde_json::Value>,
) -> Result<()> {
    archive.start_file(member, options.clone())?;
    archive.write_all(bytes)?;
    entries.push(serde_json::json!({"path":member,"size":bytes.len(),"sha256":hex(&Sha256::digest(bytes))}));
    Ok(())
}

fn manifest_bytes(entries: &[serde_json::Value]) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec_pretty(&serde_json::json!({"version":1,"entries":entries}))?)
}

fn write_manifest<W: Write + Seek>(
    archive: &mut ZipWriter<W>, member: &str, options: FullFileOptions<'static, 'static>, entries: &[serde_json::Value],
) -> Result<()> {
    archive.start_file(member, options.clone())?;
    archive.write_all(&manifest_bytes(entries)?)?;
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sanitize_label(label: &str) -> String {
    label.chars().map(|character| if u32::from(character) < 32 || "<>:\"/\\|?*".contains(character) { '-' } else { character }).collect()
}

fn archive_options(timestamp: &Timestamp) -> Result<FullFileOptions<'static, 'static>> {
    let date = if (315_532_800..4_354_819_200).contains(&timestamp.seconds) {
        let text = timestamp.to_string();
        let year = text[0..4].parse().map_err(|_| Error::Data("Export Archive: Restore Its Seal Date"))?;
        let number = |start, end| text[start..end].parse::<u8>().map_err(|_| Error::Data("Export Archive: Restore Its Seal Date"));
        DateTime::from_date_and_time(year, number(5, 7)?, number(8, 10)?, number(11, 13)?, number(14, 16)?, number(17, 19)?)
            .map_err(|_| Error::Data("Export Archive: Restore Its Seal Date"))?
    } else {
        DateTime::default()
    };
    let mut options = FullFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(date)
        .system(System::Unix)
        .unix_permissions(0o644);
    // NTFS Time Retains Dates Outside DOS's Range and Subsecond Seal Precision.
    let ticks = (i128::from(timestamp.seconds) + 11_644_473_600) * 10_000_000 + i128::from(timestamp.nanos) / 100;
    let ticks = u64::try_from(ticks).map_err(|_| Error::Data("Export Archive: Restore a Seal Date After 1601"))?;
    let mut extra = vec![0; 4];
    extra.extend_from_slice(&1u16.to_le_bytes());
    extra.extend_from_slice(&24u16.to_le_bytes());
    for _ in 0..3 {
        extra.extend_from_slice(&ticks.to_le_bytes());
    }
    options.add_extra_field(0x000a, extra, false)?;
    Ok(options)
}

fn evidence_projection(archive: &ArchivedExecution) -> Result<BTreeMap<String, serde_json::Value>> {
    let execution = &archive.execution;
    let mut kinds = BTreeMap::<String, Vec<serde_json::Value>>::new();
    // The Execution's Own Lifecycle Evidence Folds Into execution.json; Every Failure and Gap Into issues.json.
    let mut progress = Vec::new();
    let mut statistics = Vec::new();
    let mut documents = Vec::new();
    let mut reports = Vec::new();
    let mut catalog = project_message("harmos.model.v1.Declarations", &execution.catalog)?;
    let declarations = Declarations::decode(execution.catalog.as_slice())?;
    let types = declarations
        .types
        .map(DescriptorPool::from_file_descriptor_set)
        .transpose()
        .map_err(|source| Error::Invalid(format!("Project Declarations: Restore Their Frozen Types: {source}")))?;
    for (index, section) in declarations.sections.iter().enumerate() {
        let descriptor = dokime_protocol::descriptor_pool()
            .get_message_by_name(&section.r#type)
            .or_else(|| types.as_ref().and_then(|pool| pool.get_message_by_name(&section.r#type)));
        if let Some(descriptor) = descriptor {
            let value = DynamicMessage::decode(descriptor, section.payload.as_slice())?;
            catalog["sections"][index]["payload"] = project_dynamic(&value)?;
        }
    }
    let origin = execution.origin.as_ref().map(|origin| project_message("dokime.model.v1.Origin", &origin.encode_to_vec())).transpose()?;
    let schemas = project_message("dokime.host.v1.FrozenSchemas", &crate::frozen_schemas(&execution.catalog)?.encode_to_vec())?;
    // A Report's HTML Ships as report.html, So Only Its Identity and Seals Stay Here.
    for report in &archive.reports {
        reports.push(serde_json::json!({"identifier":report.identifier,"document":report.document.as_ref().map(|document| project_message("dokime.model.v1.Document", &document.encode_to_vec())).transpose()?,"execution_seal":hex(&report.execution_seal),"seal":hex(&report.seal)}));
    }
    for evidence in &archive.evidence {
        let (kind, message) = match evidence.kind.as_str() {
            kind if kind.starts_with("step:") || kind.starts_with("attempt:") => ("steps", None),
            kind if kind.starts_with("record:") => ("records", Some("dokime.host.v1.evidence.RecordsAppendRequest")),
            kind if kind.starts_with("criterion:") => ("criteria", Some("dokime.plugin.v1.CriteriaEvaluateResponse")),
            "prompt" => ("prompts", Some("dokime.host.v1.PromptsCreateRequest")),
            "answer" => ("prompts", Some("dokime.host.v1.PromptsCreateResponse")),
            "client:answer" => ("prompts", Some("dokime.host.v1.PromptsCreateResponse")),
            "log" => ("records", Some("dokime.host.v1.evidence.LogsAppendRequest")),
            "progress" => ("progress", Some("dokime.model.v1.ExecutionProgressValue")),
            "traceability" => ("traceability", Some("dokime.model.v1.TraceabilityEntry")),
            "capture:gap" => ("issues", Some("dokime.model.v1.CaptureGap")),
            "read:statistics" => ("statistics", None),
            "document:part" => ("documents", Some("dokime.host.v1.DocumentsAppendPartsRequest")),
            "execution:failure" | "streams:failure" | "streams:gap" | "cleanup:failure" => ("issues", None),
            kind => return Err(Error::Invalid(format!("Export Evidence: Add a Named JSON Projection for Evidence Kind {kind}"))),
        };
        let mut payload = match message {
            Some(message) => project_message(message, &evidence.payload)?,
            None if evidence.kind == "streams:gap" => serde_json::from_slice(&evidence.payload)?,
            None if evidence.kind.ends_with(":failure") => serde_json::json!(
                String::from_utf8(evidence.payload.clone())
                    .map_err(|source| Error::Invalid(format!("Project Failure: Restore Its UTF-8 Cause: {source}")))?
            ),
            None if evidence.kind == "read:statistics" => {
                let read = StatisticsRead::decode(evidence.payload.as_slice())?;
                serde_json::json!({"request":read.request.as_ref().map(|request| project_message("dokime.host.v1.EvidenceStatisticsRequest", &request.encode_to_vec())).transpose()?,"after":read.after,"through":read.through,"response":read.response.as_ref().map(|response| project_message("dokime.host.v1.EvidenceStatisticsResponse", &response.encode_to_vec())).transpose()?})
            }
            None => serde_json::json!(evidence.payload),
        };
        if evidence.kind.starts_with("record:") {
            let record = RecordsAppendRequest::decode(evidence.payload.as_slice())?;
            let catalog = Declarations::decode(execution.catalog.as_slice())?;
            let pool = catalog
                .types
                .map(DescriptorPool::from_file_descriptor_set)
                .transpose()
                .map_err(|source| Error::Invalid(format!("Project Records: Restore Their Frozen Types: {source}")))?;
            for section in catalog.sections {
                if section.r#type != "dokime.model.v1.RecordContracts" {
                    continue;
                }
                let contracts = RecordContracts::decode(section.payload.as_slice())?;
                let Some(contract) = contracts
                    .records
                    .iter()
                    .find(|contract| contract.metadata.as_ref().is_some_and(|metadata| metadata.identifier == record.kind))
                else {
                    continue;
                };
                let descriptor = pool
                    .as_ref()
                    .and_then(|pool| pool.get_message_by_name(&contract.message))
                    .ok_or(Error::Data("Project Records: Restore Their Frozen Row Descriptor"))?;
                let row = DynamicMessage::decode(descriptor, record.payload.as_slice())?;
                payload["payload"] = project_dynamic(&row)?;
            }
        }
        let entry = serde_json::json!({"position":evidence.position,"kind":evidence.kind,"step":evidence.step,"operation":evidence.operation,"attempt":evidence.attempt,"source_ns":evidence.source_ns,"receipt_ns":evidence.receipt_ns,"payload":payload});
        match kind {
            "progress" => progress.push(entry),
            "statistics" => statistics.push(entry),
            "documents" => documents.push(entry),
            kind => kinds.entry(kind.into()).or_default().push(entry),
        }
    }
    for note in &archive.notes {
        kinds.entry("notes".into()).or_default().push(project_message("dokime.host.v1.evidence.OperatorNote", &note.encode_to_vec())?);
    }
    for artifact in &archive.artifacts {
        kinds.entry("artifacts".into()).or_default().push(artifact_projection(artifact)?);
    }
    if let Some(outcome) = &execution.outcome {
        kinds.entry("outcome".into()).or_default().push(project_message("dokime.host.v1.ExecutionOutcome", &outcome.encode_to_vec())?);
    }
    if let Some(origin::Kind::PluginRun(run)) = execution.origin.as_ref().and_then(|origin| origin.kind.as_ref())
        && let Some(case) = &run.test_case
    {
        kinds
            .entry("parameters".into())
            .or_default()
            .push(project_message("dokime.model.v1.MapValue", &MapValue { values: case.parameters.clone() }.encode_to_vec())?);
    }
    kinds.insert(
        "execution".into(),
        vec![serde_json::json!({"identifier":execution.identifier,"cycle":execution.cycle,"origin":origin,"catalog":catalog,"schemas":schemas,"seal":hex(&archive.seal),"termination":execution.termination,"sealed_at":execution.sealed_at.as_ref().map(ToString::to_string),"progress":progress,"statistics":statistics,"documents":documents,"reports":reports})],
    );
    // A Kind the Execution Never Recorded Has No File.
    Ok(kinds.into_iter().map(|(kind, values)| (kind, serde_json::Value::Array(values))).collect())
}

fn artifact_projection(artifact: &StoredArtifact) -> Result<serde_json::Value> {
    Ok(
        serde_json::json!({"artifact":artifact.artifact.as_ref().map(|metadata| project_message("dokime.model.v1.ArtifactMetadata", &metadata.encode_to_vec())).transpose()?,"request":artifact.request.as_ref().map(|request| project_message("dokime.host.v1.content.ArtifactsCreateRequest", &request.encode_to_vec())).transpose()?}),
    )
}

fn project_message(name: &str, bytes: &[u8]) -> Result<serde_json::Value> {
    let descriptor = dokime_protocol::descriptor_pool()
        .get_message_by_name(name)
        .ok_or_else(|| Error::Invalid(format!("Project Evidence: Restore Descriptor {name}")))?;
    let message = DynamicMessage::decode(descriptor, bytes)?;
    project_dynamic(&message)
}

fn project_dynamic(message: &DynamicMessage) -> Result<serde_json::Value> {
    let mut object = BTreeMap::<String, serde_json::Value>::new();
    for field in message.descriptor().fields() {
        if field.supports_presence() && !message.has_field(&field) {
            continue;
        }
        let value = message.get_field(&field);
        object.insert(field.name().into(), project_value(&value)?);
    }
    Ok(serde_json::to_value(object)?)
}

fn project_value(value: &Value) -> Result<serde_json::Value> {
    Ok(match value {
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
        Value::Message(value) => project_dynamic(value)?,
        Value::List(values) => serde_json::Value::Array(values.iter().map(project_value).collect::<Result<Vec<_>>>()?),
        Value::Map(values) => {
            let mut object = BTreeMap::<String, serde_json::Value>::new();
            for (key, value) in values {
                let key = match key {
                    MapKey::Bool(value) => value.to_string(),
                    MapKey::I32(value) => value.to_string(),
                    MapKey::I64(value) => value.to_string(),
                    MapKey::U32(value) => value.to_string(),
                    MapKey::U64(value) => value.to_string(),
                    MapKey::String(value) => value.clone(),
                };
                object.insert(key, project_value(value)?);
            }
            serde_json::to_value(object)?
        }
    })
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Evidence, Execution};
    use dokime_protocol::host::{ExecutionOutcome, UnevaluatedOutcome, execution_outcome};
    use dokime_protocol::host::{PromptsCreateRequest, PromptsCreateResponse};
    use dokime_protocol::model::RecordContract;
    use dokime_protocol::model::{Metadata, Origin, PluginRun, Suite, Suites, Termination, TestCase, TestCaseTemplate};
    use dokime_protocol::plugin::CriteriaEvaluateResponse;
    use harmos_protocol::model::Section;
    use prost_types::FileDescriptorSet;
    use std::io::Cursor;
    use zip::{ZipArchive, extra_fields::ExtraField};

    #[test]
    fn archive_label_sanitization_preserves_units_and_spaces() {
        assert_eq!(sanitize_label("Temperature [°C] / A:B<C>D\\E|F?G*H\0"), "Temperature [°C] - A-B-C-D-E-F-G-H-");
        assert_eq!(sanitize_label("Keep . spaces \u{7f}\u{85}"), "Keep . spaces \u{7f}\u{85}");
    }

    #[test]
    fn archive_timestamps_retain_epoch_and_subsecond_seal_times() -> Result<()> {
        for (timestamp, ticks) in [
            (Timestamp { seconds: 0, nanos: 0 }, 116_444_736_000_000_000u64),
            (
                Timestamp {
                    seconds: 1_732_018_482,
                    nanos: 123_456_700,
                },
                133_764_920_821_234_567u64,
            ),
        ] {
            let mut bytes = Vec::new();
            let mut archive = ZipWriter::new_stream(&mut bytes);
            let mut entries = Vec::new();
            write_entry(&mut archive, "report.html", archive_options(&timestamp)?, b"report", &mut entries)?;
            archive.finish()?;
            let mut archive = ZipArchive::new(Cursor::new(bytes))?;
            let entry = archive.by_name("report.html")?;
            let modified = entry.extra_data_fields().find_map(|field| match field {
                ExtraField::Ntfs(value) => Some(value.mtime()),
                _ => None,
            });
            assert_eq!(modified, Some(ticks));
        }
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cycle_archive_has_ordered_folders_complete_manifests_and_seal_times() -> Result<()> {
        let root = tempfile::tempdir()?;
        let (store, _attached) = Store::open_attached(root.path()).await?;
        let time = Timestamp { seconds: 1_732_018_482, nanos: 0 };
        let suites = Suites {
            suites: vec![Suite {
                templates: vec![TestCaseTemplate {
                    metadata: Some(Metadata {
                        identifier: "confirmation".into(),
                        label: "Confirmation [°C]".into(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }],
                ..Default::default()
            }],
        };
        let catalog = Declarations {
            sections: vec![Section {
                r#type: "dokime.model.v1.Suites".into(),
                payload: suites.encode_to_vec(),
            }],
            ..Default::default()
        };
        let ids = ["z-first", "a-second", "n-never-started"];
        let summary = CycleSummary {
            cycle_id: "cycle".into(),
            updated_at: Some(time),
            ..Default::default()
        };
        for (index, id) in ids.iter().enumerate() {
            let execution = Execution {
                identifier: (*id).into(),
                cycle: "cycle".into(),
                catalog: catalog.encode_to_vec(),
                origin: Some(Origin {
                    kind: Some(origin::Kind::PluginRun(PluginRun {
                        plugin: "plugin".into(),
                        template: "confirmation".into(),
                        digest: vec![1],
                        started_at: Some(time),
                        test_case: Some(TestCase::default()),
                    })),
                }),
                ..Default::default()
            };
            store.create(&execution)?;
            if index < 2 {
                store
                    .append(
                        id,
                        Evidence {
                            kind: "step:start".into(),
                            step: "confirm".into(),
                            attempt: 1,
                            receipt_ns: 42,
                            ..Default::default()
                        },
                    )
                    .await?;
                store
                    .close(
                        id,
                        Termination::Completed,
                        ExecutionOutcome {
                            attribution: Some(execution_outcome::Attribution::NotEvaluated(UnevaluatedOutcome {
                                termination: Termination::Completed as i32,
                                reason: String::new(),
                            })),
                        },
                    )
                    .await?;
                store.seal(
                    id,
                    Timestamp {
                        seconds: time.seconds + index as i64 * 2,
                        nanos: 0,
                    },
                )?;
            } else {
                store
                    .seal_unstarted(
                        id,
                        Timestamp {
                            seconds: time.seconds + index as i64 * 2,
                            nanos: 0,
                        },
                    )
                    .await?;
            }
        }
        let mut outputs = Vec::new();
        for _ in 0..2 {
            let mut contents = HashMap::new();
            for id in ids {
                contents.insert(
                    id.into(),
                    ArchivedContent {
                        template_label: Some("Confirmation [°C]".into()),
                        report: Some(report(id.as_bytes())?),
                        ..Default::default()
                    },
                );
            }
            let content = ArchivedContent {
                report: Some(report(b"cycle")?),
                ..Default::default()
            };
            let mut bytes = Vec::new();
            store.write_cycle_archive(summary.clone(), NonZeroUsize::new(1).unwrap(), &mut bytes, &mut contents, content)?;
            outputs.push(bytes);
        }
        assert_eq!(Sha256::digest(&outputs[0]), Sha256::digest(&outputs[1]));
        let mut archive = ZipArchive::new(Cursor::new(&outputs[0]))?;
        // Only the Kinds Each Execution Recorded Have a File.
        let mut expected = Vec::new();
        for index in 1..=3 {
            let prefix = format!("executions/{index:02} Confirmation [°C]/");
            let data: &[&str] =
                if index == 3 { &["execution", "outcome", "parameters"] } else { &["execution", "outcome", "parameters", "steps"] };
            expected.extend(data.iter().map(|kind| format!("{prefix}data/{kind}.json")));
            expected.push(format!("{prefix}{NATIVE}"));
            expected.push(format!("{prefix}report.html"));
            expected.push(format!("{prefix}manifest.json"));
        }
        expected.extend(["data/cycle.json".into(), "report.html".into(), "manifest.json".into()]);
        assert_eq!(archive.file_names().collect::<result::Result<Vec<_>, _>>()?, expected.iter().map(String::as_str).collect::<Vec<_>>());
        for name in &expected {
            let mut entry = archive.by_name(name)?;
            let timestamp = match name.strip_prefix("executions/") {
                Some(suffix) if !suffix.is_empty() => Timestamp {
                    seconds: time.seconds + (suffix[..2].parse::<i64>().unwrap() - 1) * 2,
                    nanos: 0,
                },
                _ => time,
            };
            assert_eq!(
                entry.last_modified(),
                Some(DateTime::from_date_and_time(2024, 11, 19, 12, 14, 42 + (timestamp.seconds - time.seconds) as u8).unwrap())
            );
            if !name.ends_with("manifest.json") {
                continue;
            }
            let manifest: serde_json::Value = serde_json::from_reader(&mut entry)?;
            drop(entry);
            let prefix = name.strip_suffix("manifest.json").unwrap();
            for member in manifest["entries"].as_array().unwrap() {
                let mut bytes = Vec::new();
                archive.by_name(&format!("{prefix}{}", member["path"].as_str().unwrap()))?.read_to_end(&mut bytes)?;
                assert_eq!(member["size"], bytes.len());
                assert_eq!(member["sha256"], hex(&Sha256::digest(&bytes)));
            }
        }
        let steps: serde_json::Value = serde_json::from_reader(archive.by_name("executions/01 Confirmation [°C]/data/steps.json")?)?;
        assert_eq!(
            steps,
            serde_json::json!([{"attempt":1,"kind":"step:start","operation":"","payload":[],"position":store.evidence_of_kinds("z-first", &["step:start"], i64::MAX as u64)?[0].position,"receipt_ns":42,"source_ns":0,"step":"confirm"}])
        );
        let outcome: serde_json::Value = serde_json::from_reader(archive.by_name("executions/03 Confirmation [°C]/data/outcome.json")?)?;
        assert_eq!(outcome[0]["not_evaluated"]["termination"], Termination::NotRun as i32);
        Ok(())
    }

    #[test]
    fn archive_members_keep_output_paths_and_media_type_extensions() -> Result<()> {
        assert_eq!(super::file_name("growing/0193", "text/plain"), "growing/0193.txt");
        assert_eq!(super::file_name("device.log", "text/plain"), "device.log");
        assert_eq!(super::file_name("trace.CSV", "text/csv; charset=utf-8"), "trace.CSV");
        assert_eq!(super::file_name("blob", "application/octet-stream"), "blob");
        let mut used = std::collections::HashSet::new();
        assert_eq!(super::unique_member("artifacts/logs/a.log", &mut used)?, "artifacts/logs/a.log");
        assert_eq!(super::unique_member("artifacts/logs/a.log", &mut used)?, "artifacts/logs/a (2).log");
        assert_eq!(super::unique_member("artifacts/logs/README", &mut used)?, "artifacts/logs/README");
        assert_eq!(super::unique_member("artifacts/logs/README", &mut used)?, "artifacts/logs/README (2)");
        assert!(super::unique_member("artifacts/../escape", &mut used).is_err());
        Ok(())
    }

    #[test]
    fn evidence_projection_decodes_fixed_records_criteria_prompts_notes_and_parameters() -> Result<()> {
        let value = dokime_protocol::model::Value {
            kind: Some(dokime_protocol::model::value::Kind::UnsignedInteger(u64::MAX)),
        };
        let contracts = RecordContracts {
            records: vec![RecordContract {
                metadata: Some(Metadata {
                    identifier: "reading".into(),
                    ..Default::default()
                }),
                message: "dokime.model.v1.Value".into(),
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
        let execution = Execution {
            catalog: catalog.encode_to_vec(),
            origin: Some(Origin {
                kind: Some(origin::Kind::PluginRun(PluginRun {
                    test_case: Some(TestCase {
                        parameters: HashMap::from([("limit".into(), value.clone())]),
                        ..Default::default()
                    }),
                    ..Default::default()
                })),
            }),
            ..Default::default()
        };
        let record = RecordsAppendRequest {
            kind: "reading".into(),
            payload: value.encode_to_vec(),
            ..Default::default()
        };
        let criterion = CriteriaEvaluateResponse { passed: true };
        let prompt = PromptsCreateRequest {
            prompt: "confirm".into(),
            ..Default::default()
        };
        let answer = PromptsCreateResponse {
            prompt: "confirm".into(),
            accepted: true,
            ..Default::default()
        };
        let evidence = [
            ("record:reading", record.encode_to_vec()),
            ("criterion:confirmed", criterion.encode_to_vec()),
            ("prompt", prompt.encode_to_vec()),
            ("answer", answer.encode_to_vec()),
            ("streams:gap", br#"{"stream":"reading","missed":3,"start_ns":10,"end_ns":40}"#.to_vec()),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (kind, payload))| Evidence {
            position: index as u64 + 1,
            kind: kind.into(),
            payload,
            ..Default::default()
        })
        .collect();
        let archive = ArchivedExecution {
            execution,
            evidence,
            notes: vec![OperatorNote {
                note_id: "note".into(),
                ..Default::default()
            }],
            seal: Vec::new(),
            case: String::new(),
            label: String::new(),
            reports: Vec::new(),
            artifacts: Vec::new(),
        };
        let projection = evidence_projection(&archive)?;
        assert_eq!(projection["records"][0]["payload"]["payload"]["unsigned_integer"], u64::MAX);
        assert_eq!(projection["execution"][0]["schemas"]["records"][0]["record_type"], "reading");
        assert_eq!(projection["criteria"][0]["payload"]["passed"], true);
        assert_eq!(projection["prompts"][1]["payload"]["accepted"], true);
        assert_eq!(projection["issues"][0]["payload"], serde_json::json!({"stream":"reading","missed":3,"start_ns":10,"end_ns":40}));
        assert_eq!(projection["notes"][0]["note_id"], "note");
        assert_eq!(projection["parameters"][0]["values"]["limit"]["unsigned_integer"], u64::MAX);
        let json = serde_json::to_string(&projection["records"])?;
        assert!(json.contains("18446744073709551615"));
        assert!(!json.contains("18,446"));
        Ok(())
    }

    fn report(bytes: &[u8]) -> Result<ArchivedNativeFile> {
        let mut file = tempfile::NamedTempFile::new()?;
        file.write_all(bytes)?;
        Ok(ArchivedNativeFile {
            path: file.into_temp_path(),
            reference: FileReference {
                length: bytes.len() as u64,
                sha256: Sha256::digest(bytes).to_vec(),
                ..Default::default()
            },
        })
    }
}
