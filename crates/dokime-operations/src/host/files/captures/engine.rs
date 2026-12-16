/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// File Capture Passes Over Harmos Sources

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

// Third Party Imports
use harmos_protocol::model::FileMetadata;
use prost::Message;
use tokio::sync::watch;
use tokio::time::{Instant, MissedTickBehavior};
use uuid::Uuid;

// Local Imports
use crate::host::Context;
use crate::host::content::{
    self,
    growing::{self, GrowingArtifact},
};
use crate::host::files::sources::{self, Change, Chunk, Cursor, Source, SourceFile};
use crate::host::files::transfer::Production;
use crate::{Error, Result};
use dokime_protocol::host::files::{CapturesCopyResponse, CapturesStopResponse};
use dokime_protocol::model::{ArtifactScope, CaptureGap, CaptureGapReason, CapturedArtifact};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// One Capture of a Source Into Its Caller's Execution: What It Tracks per File and What It Produced.
pub(crate) struct Capture {
    context: Context,
    action: &'static str,
    plugin: String,
    execution: String,
    source: Source,
    output: String,
    mode: Mode,
    files: BTreeMap<String, Tracked>,
    artifacts: Vec<CapturedArtifact>,
    gaps: Vec<CaptureGap>,
    failing: bool,
    /// Whether the Source Has Outgrown the File Limit, So Only Its Newest Files Are Read.
    bounded: bool,
}

/// What a Capture Knows About One Source File.
#[derive(Default)]
struct Tracked {
    /// Stream: Where the File Was Read Up To; None Reads It From the Start.
    cursor: Option<Cursor>,
    /// Stream: The Open Writer of the One Artifact Its Bytes Append To; None While Retired or After Its Writer Was Lost.
    artifact: Option<GrowingArtifact>,
    /// Stream: When Its Bytes Last Appended, So a Rotated File Left Quiet Closes Its Artifact.
    grown: Option<Instant>,
    /// Stream: Whether Its Artifact Was Retired; a Retired File Written Again Keeps Its Writer, So Its Bytes Are Copied
    /// Forward at Most Once.
    retired: bool,
    /// Mirror: The Listing of the Version Its Artifact Holds.
    copied: Option<SourceFile>,
}

/* === Enums === */

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Every Selected File Once, Whole.
    Copy,
    /// New Bytes of Every Selected File Appended to One Growing Artifact per File.
    Stream,
    /// Every New or Changed Selected File Whole, Replacing Its One Artifact With Its Latest Version.
    Mirror,
}

/* === Traits === */

/* === Implementations === */

impl Capture {
    /// Admits the Caller's Source Before the Call Returns: a Stream Starts Existing Files at Their Current End and a Mirror
    /// Copies the Current Selection.
    pub(crate) async fn open(context: &Context, action: &'static str, source: Option<Source>, output: String, mode: Mode) -> Result<Self> {
        let caller = context.caller.as_ref().ok_or_else(|| Error::Permission(format!("{action}: Call From a Plugin Execution")))?;
        let source = sources::source(action, source)?;
        sources::validate_output(action, &output, source.include.is_empty())?;
        let mut capture = Self {
            context: context.clone(),
            action,
            plugin: caller.plugin.name.clone(),
            execution: caller.execution.clone(),
            source,
            output,
            mode,
            files: BTreeMap::new(),
            artifacts: Vec::new(),
            gaps: Vec::new(),
            failing: false,
            bounded: false,
        };
        match mode {
            Mode::Stream => {
                for file in capture.list().await?.files {
                    let cursor = Cursor {
                        identity: file.identity,
                        offset: file.size,
                    };
                    capture.files.insert(
                        file.path,
                        Tracked {
                            cursor: Some(cursor),
                            ..Tracked::default()
                        },
                    );
                }
            }
            Mode::Mirror => capture.pass(false).await?,
            Mode::Copy => {}
        }
        Ok(capture)
    }
    pub(crate) fn execution(&self) -> &str {
        &self.execution
    }
    /// Copies Every Selected File Once; a Single-File Source Must Name an Existing File.
    pub(crate) async fn copy(mut self) -> Result<CapturesCopyResponse> {
        let single = self.source.include.is_empty();
        self.pass(true).await?;
        if single && self.artifacts.is_empty() {
            return Err(Error::NotFound(format!("{}: Name an Existing Source File", self.action)));
        }
        Ok(CapturesCopyResponse {
            artifacts: self.artifacts,
            gaps: self.gaps,
        })
    }
    /// Passes Every Interval Until Stopped or the Host Shuts Down, Then Takes the Final Pass.
    pub(crate) async fn run(mut self, mut stop: watch::Receiver<bool>, interval: Duration) -> CapturesStopResponse {
        let host = self.context.host.clone();
        let mut changes = host.changes();
        // The Call Already Took the First Pass, So the Next Runs One Interval Later.
        let mut ticks = tokio::time::interval_at(Instant::now() + interval, interval);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        // A Quiet Source Appends Nothing, So Its Growing Artifacts Renew Their Writers Between Appends.
        let renewal = growing::renewal_interval();
        let mut renewals = tokio::time::interval_at(Instant::now() + renewal, renewal);
        renewals.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = stopped(&mut stop) => break,
                changed = changes.changed() => if changed.is_err() || host.shutting_down() { break },
                _ = ticks.tick() => self.live().await,
                _ = renewals.tick() => self.renew().await,
            }
        }
        self.finish().await
    }
    // A Failed Pass Loses Nothing: Cursors Stay Put and the Next Interval Retries, Logging Once per Outage.
    async fn live(&mut self) {
        match self.pass(false).await {
            Ok(()) if self.failing => {
                self.failing = false;
                tracing::info!(execution = %self.execution, action = self.action, "File Capture Resumed");
            }
            Err(error) if !self.failing => {
                self.failing = true;
                tracing::warn!(execution = %self.execution, %error, "File Capture Pass Failed; Retrying Every Interval");
            }
            _ => {}
        }
    }
    // Every Growing Artifact Renews at Once, So Slow Storage Never Queues One Writer Past Its Session Behind Another.
    async fn renew(&mut self) {
        let mut renewing = tokio::task::JoinSet::new();
        for (path, tracked) in &mut self.files {
            let Some(mut artifact) = tracked.artifact.take() else { continue };
            let path = path.clone();
            renewing.spawn(async move {
                let renewed = artifact.keep_alive().await;
                (path, artifact, renewed)
            });
        }
        while let Some(joined) = renewing.join_next().await {
            let Ok((path, artifact, renewed)) = joined else { continue };
            let Some(tracked) = self.files.get_mut(&path) else { continue };
            tracked.artifact = Some(artifact);
            if let Err(error) = renewed
                && let Err(error) = self.lost(&path, error).await
            {
                tracing::warn!(execution = %self.execution, %error, "Renew Streamed Artifact; Storage May Abandon It While Its Source Is Quiet");
            }
        }
    }
    async fn finish(mut self) -> CapturesStopResponse {
        if let Err(error) = self.pass(true).await {
            tracing::warn!(execution = %self.execution, %error, "Final File Capture Pass Failed");
        }
        // Every Stream File Closes at Once, So a Long Rotation Never Waits Out Its Writers' Sessions One by One.
        let mut closing = tokio::task::JoinSet::new();
        for (path, tracked) in &mut self.files {
            let Some(artifact) = tracked.artifact.take() else { continue };
            let path = path.clone();
            closing.spawn(async move { (path, artifact.close().await) });
        }
        let mut closed = Vec::new();
        while let Some(joined) = closing.join_next().await {
            let (path, result) = match joined {
                Ok(joined) => joined,
                Err(error) => (String::new(), Err(Error::Invalid(format!("Close Streamed Artifact: {error}")))),
            };
            match result {
                Ok(artifact) => closed.push(CapturedArtifact {
                    artifact: artifact.filename,
                    size_bytes: artifact.size_bytes,
                }),
                // Sealing Closes an Artifact Left Growing With Every Byte It Holds.
                Err(error) => {
                    if let Err(error) = self.lost(&path, error).await {
                        tracing::warn!(execution = %self.execution, %error, "Close Streamed Artifact");
                    }
                }
            }
        }
        closed.sort_by(|a, b| a.artifact.cmp(&b.artifact));
        for artifact in closed {
            self.report(artifact);
        }
        CapturesStopResponse {
            artifacts: self.artifacts,
            gaps: self.gaps,
        }
    }
    /// One Pass Over the Current Selection; the Final One Reads Every Stream to Its Current End.
    async fn pass(&mut self, last: bool) -> Result<()> {
        let sources::Listing { files: listing, left } = match self.list().await {
            Ok(listing) => listing,
            Err(error) => {
                if last {
                    self.interrupted(self.files.keys().cloned().collect()).await;
                }
                return Err(error);
            }
        };
        // A File Leaving a Newest Selection Still Exists, So It Keeps Its Cursor; Any Other Leaving Stream File Vanished.
        // Either Way Its Artifact Closes, So Rotated Logs Never Hold Open, Renewed Uploads for the Rest of a Long Run.
        if self.mode == Mode::Stream {
            let listed = listing.iter().map(|file| file.path.as_str()).collect::<BTreeSet<_>>();
            let gone = self.files.keys().filter(|path| !listed.contains(path.as_str())).cloned().collect::<Vec<_>>();
            for path in gone {
                if left.contains(&path) {
                    // An Older File the Limit Left Out Is Done With, So It Is Forgotten Rather Than Tracked for the Rest of the Run.
                    self.retire(&path).await?;
                    self.files.remove(&path);
                } else if self.source.newest {
                    self.retire(&path).await?;
                } else {
                    self.vanished(&path).await?;
                }
            }
        }
        // A File Older Than the Newest Listed One Has Rotated Out; It Closes Once Quiet, While a Lone Quiet File Keeps Renewing.
        let modified = |file: &SourceFile| file.modified.as_ref().map(|at| (at.seconds, at.nanos));
        let newest = listing.iter().filter_map(modified).max();
        let rotated = listing
            .iter()
            .filter(|file| modified(file).is_some_and(|at| Some(at) < newest))
            .map(|file| file.path.clone())
            .collect::<Vec<_>>();
        let mut failure = None;
        for file in listing {
            let taken = match self.mode {
                Mode::Stream => self.stream(&file, last).await,
                Mode::Copy => self.version(&file).await,
                Mode::Mirror => self.mirror(&file).await,
            };
            if let Err(error) = taken {
                if last {
                    self.interrupted(vec![file.path.clone()]).await;
                }
                failure.get_or_insert(error);
            }
        }
        if self.mode == Mode::Stream && !last {
            let renewal = growing::renewal_interval();
            for path in rotated {
                let quiet = self
                    .files
                    .get(&path)
                    .filter(|tracked| !tracked.retired)
                    .and_then(|tracked| tracked.grown)
                    .is_some_and(|grown| grown.elapsed() >= renewal);
                if quiet && let Err(error) = self.retire(&path).await {
                    failure.get_or_insert(error);
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }
    // Appends the File's New Bytes; Truncation and Replacement Restart It at Offset 0 Behind a Gap.
    async fn stream(&mut self, file: &SourceFile, last: bool) -> Result<()> {
        let name = sources::artifact_name(self.action, &self.output, &file.path)?;
        let limit = self.limit();
        loop {
            let cursor = self.files.get(&file.path).and_then(|tracked| tracked.cursor.clone());
            let chunk = self.read(file, cursor.as_ref()).await?;
            match (chunk.change, &cursor) {
                (Some(Change::Vanished), _) => return self.vanished(&file.path).await,
                (Some(change), Some(cursor)) => self.gap(&name, cursor.offset, sources::reason(change)).await,
                _ => {}
            }
            let read = chunk.data.len() as u64;
            if !chunk.data.is_empty()
                && let Err(error) = self.append(&file.path, &name, &chunk.data).await
            {
                // The Cursor Stays Put Until an Append Lands, So the Lost Writer's Replacement Takes the Same Bytes.
                self.lost(&file.path, error).await?;
                self.append(&file.path, &name, &chunk.data).await?;
            }
            self.files.entry(file.path.clone()).or_default().cursor = Some(chunk.cursor);
            if !last || read < limit {
                return Ok(());
            }
        }
    }
    // Appends to the Stream File's Artifact, Opening One When It Has None.
    async fn append(&mut self, path: &str, name: &str, data: &[u8]) -> Result<()> {
        let tracked = self.files.entry(path.to_owned()).or_default();
        let artifact = match &mut tracked.artifact {
            Some(artifact) => artifact,
            None => tracked.artifact.insert(continued(&self.context, &self.execution, name).await?),
        };
        artifact.append(data).await?;
        tracked.grown = Some(Instant::now());
        Ok(())
    }
    // Copies a File Whole as Its Own Complete Artifact; a Change Mid-Copy Ends It Early.
    async fn version(&mut self, file: &SourceFile) -> Result<()> {
        let name = sources::artifact_name(self.action, &self.output, &file.path)?;
        let limit = self.limit();
        let mut artifact = None;
        let mut cursor: Option<Cursor> = None;
        loop {
            let chunk = match self.read(file, cursor.as_ref()).await {
                Ok(chunk) => chunk,
                Err(error) => {
                    if let Some(artifact) = artifact {
                        let offset = cursor.map_or(0, |cursor| cursor.offset);
                        self.close(artifact).await?;
                        self.gap(&name, offset, CaptureGapReason::Interrupted).await;
                    }
                    return Err(error);
                }
            };
            if let Some(change) = chunk.change {
                // A File Gone Before Its First Byte Is Simply Not Selected.
                if let Some(cursor) = &cursor {
                    self.gap(&name, cursor.offset, sources::reason(change)).await;
                }
                break;
            }
            let artifact = match &mut artifact {
                Some(artifact) => artifact,
                None => artifact.insert(open(&self.context, &self.execution, &name).await?),
            };
            artifact.append(&chunk.data).await?;
            let read = chunk.data.len() as u64;
            cursor = Some(chunk.cursor);
            if read < limit {
                break;
            }
        }
        if let Some(artifact) = artifact {
            self.close(artifact).await?;
        }
        Ok(())
    }
    // Copies a New or Changed File Whole, Then Records It as the File's One Artifact in Place of Its Previous Version; a
    // Change or Failure Mid-Copy Keeps the Previous Version and the Next Pass Copies the File Again.
    async fn mirror(&mut self, file: &SourceFile) -> Result<()> {
        if self.files.get(&file.path).and_then(|tracked| tracked.copied.as_ref()) == Some(file) {
            return Ok(());
        }
        let name = sources::artifact_name(self.action, &self.output, &file.path)?;
        let limit = self.limit();
        let mut chunk = self.read(file, None).await?;
        // A File Gone Before Its First Byte Is Simply Not Selected.
        if chunk.change.is_some() {
            return Ok(());
        }
        let context = self.context.clone();
        let scope = scope(&self.execution);
        let metadata = FileMetadata {
            id: String::new(),
            scope: Some(content::artifact_scope(&scope)?.to_string()),
            media_type: sources::media_type(&name).into(),
            expected_length: None,
            expected_sha256: None,
        };
        let mut production = Production::create(&context, self.action, &format!("mirror/{}", Uuid::now_v7()), metadata).await?;
        let mut changed = false;
        let produced = async {
            loop {
                production.append(&chunk.data).await?;
                if (chunk.data.len() as u64) < limit {
                    return Ok(());
                }
                chunk = self.read(file, Some(&chunk.cursor)).await?;
                if chunk.change.is_some() {
                    changed = true;
                    return Err(Error::Cancelled(format!("{}: Copy the Changed File on the Next Pass", self.action)));
                }
            }
        }
        .await;
        let published = match production.finish(produced).await {
            Ok(published) => published,
            Err(_) if changed => return Ok(()),
            Err(error) => return Err(error),
        };
        let artifact = content::overwrite(&context, scope, &name, sources::media_type(&name), published).await?;
        // The Result Holds Each File's One Artifact at Its Latest Size.
        self.artifacts.retain(|captured| captured.artifact != artifact.filename);
        self.artifacts.push(CapturedArtifact {
            artifact: artifact.filename,
            size_bytes: artifact.size_bytes,
        });
        self.files.entry(file.path.clone()).or_default().copied = Some(file.clone());
        Ok(())
    }
    async fn close(&mut self, artifact: GrowingArtifact) -> Result<()> {
        let closed = artifact.close().await?;
        self.report(CapturedArtifact {
            artifact: closed.filename,
            size_bytes: closed.size_bytes,
        });
        Ok(())
    }
    // The Result Holds Each Artifact Once, at Its Latest Size.
    fn report(&mut self, artifact: CapturedArtifact) {
        self.artifacts.retain(|captured| captured.artifact != artifact.artifact);
        self.artifacts.push(artifact);
    }
    // Closes a Stream File's Artifact So a Quiet File Holds No Writer, and Keeps Its Cursor; Its Next Bytes Continue the
    // Same Artifact.
    async fn retire(&mut self, path: &str) -> Result<()> {
        let Some(tracked) = self.files.get_mut(path) else { return Ok(()) };
        let Some(artifact) = tracked.artifact.take() else { return Ok(()) };
        tracked.retired = true;
        match self.close(artifact).await {
            Err(error) => self.lost(path, error).await,
            closed => closed,
        }
    }
    // A Writer Storage Expired or Fenced Is Gone for Good: It Is Dropped and a Gap Marks the Cursor, Where the File's Next
    // Bytes Continue the Same Artifact After Its Durable Bytes; Any Other Failure Is Returned.
    async fn lost(&mut self, path: &str, error: Error) -> Result<()> {
        if !growing::writer_lost(&error) {
            return Err(error);
        }
        let Some(tracked) = self.files.get_mut(path) else { return Err(error) };
        tracked.artifact = None;
        let offset = tracked.cursor.as_ref().map_or(0, |cursor| cursor.offset);
        tracing::warn!(execution = %self.execution, path, %error, "Streamed Artifact Lost Its Writer; Continuing It in a New Upload");
        let name = sources::artifact_name(self.action, &self.output, path)?;
        self.gap(&name, offset, CaptureGapReason::Interrupted).await;
        Ok(())
    }
    // A Stream File Vanishes Once: It Is Forgotten and Its Artifact Closes, So If It Appears Again Its Bytes From 0
    // Continue the Same Artifact After the Vanished Gap.
    async fn vanished(&mut self, path: &str) -> Result<()> {
        let Some(tracked) = self.files.remove(path) else { return Ok(()) };
        if let Some(cursor) = tracked.cursor {
            let name = sources::artifact_name(self.action, &self.output, path)?;
            self.gap(&name, cursor.offset, CaptureGapReason::Vanished).await;
        }
        match tracked.artifact {
            Some(artifact) => self.close(artifact).await,
            None => Ok(()),
        }
    }
    // A Final Pass That Could Not Read a Stream File Leaves Its Bytes Past the Cursor Uncaptured.
    async fn interrupted(&mut self, paths: Vec<String>) {
        for path in paths {
            let Some(offset) = self.files.get(&path).and_then(|tracked| tracked.cursor.as_ref()).map(|cursor| cursor.offset) else {
                continue;
            };
            if let Ok(name) = sources::artifact_name(self.action, &self.output, &path) {
                self.gap(&name, offset, CaptureGapReason::Interrupted).await;
            }
        }
    }
    /// Records a Gap as `capture:gap` Evidence and in the Result.
    async fn gap(&mut self, path: &str, offset: u64, reason: CaptureGapReason) {
        let gap = CaptureGap {
            path: path.to_owned(),
            offset,
            reason: reason as i32,
        };
        if let Some(caller) = &self.context.caller
            && let Err(error) = caller.evidence("capture:gap", gap.encode_to_vec(), None).await
        {
            tracing::warn!(execution = %self.execution, %error, "Record File Capture Gap");
        }
        self.gaps.push(gap);
    }
    /// A Copy Takes Every Selected File or Refuses; Continuous Modes Keep Reading the Newest Files Within the Limit.
    async fn list(&mut self) -> Result<sources::Listing> {
        let captures = &self.context.captures;
        let files = captures.sources().list(&self.plugin, &self.source).await.map_err(|error| sources::failure(self.action, error))?;
        let maximum = captures.settings().maximum_files;
        if self.mode == Mode::Copy && files.len() > maximum {
            return Err(Error::Bound(format!("{}: Narrow the Source Selection or Raise the Host's Capture File Limit", self.action)));
        }
        let listing = sources::newest(files, maximum);
        if !listing.left.is_empty() && !self.bounded {
            self.bounded = true;
            tracing::warn!(execution = %self.execution, files = listing.files.len() + listing.left.len(), "{}: Capturing Only the Newest Files Within the Host's Capture File Limit", self.action);
        }
        Ok(listing)
    }
    async fn read(&self, file: &SourceFile, cursor: Option<&Cursor>) -> Result<Chunk> {
        let read = self.context.captures.sources().read_since(&self.plugin, &self.source, file, cursor, self.limit());
        read.await.map_err(|error| sources::failure(self.action, error))
    }
    fn limit(&self) -> u64 {
        self.context.captures.settings().read_limit_bytes.max(1)
    }
}

/* === Public Functions === */

/* === Private Functions === */

// Ends Once the Capture Is Told to Stop or Its Registry Entry Is Gone.
async fn stopped(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|stopped| *stopped).await;
}

// A Stream File's One Artifact, Continued When the Execution Already Records It.
async fn continued(context: &Context, execution: &str, name: &str) -> Result<GrowingArtifact> {
    growing::continue_artifact(context, scope(execution), name, sources::media_type(name)).await
}

async fn open(context: &Context, execution: &str, name: &str) -> Result<GrowingArtifact> {
    growing::open_artifact(context, scope(execution), name, sources::media_type(name)).await
}

fn scope(execution: &str) -> ArtifactScope {
    ArtifactScope {
        execution_id: Some(execution.to_owned()),
        ..Default::default()
    }
}

/* === Tests === */
