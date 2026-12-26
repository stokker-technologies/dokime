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
use std::io::Read;

// Third Party Imports
use harmos_protocol::model::{FileReference, Upload};
use prost::Message;

// Local Imports
use crate::{Result, Store};
use dokime_protocol::host::ArchivedResult;
use dokime_protocol::host::content::ArtifactsCreateRequest;
use dokime_protocol::host::evidence::OperatorNote;
use dokime_protocol::model::ArtifactMetadata;

/* === Constants === */

pub const CONTENT_CHUNK_BYTES: usize = 64 * 1024;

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

    /// The Outcome, Parameters and Criteria as the Host Serves Them, So a Reader Never Judges Anything Itself.
    pub result: ArchivedResult,

    /// The Exporting Host's Identity, Recorded as an Import's Provenance.
    pub host: String,
}

/// A Native File the Archive Copies, Read From Its Source in Order and Checked Against Its Reference.
pub struct ArchivedNativeFile {
    pub reference: FileReference,
    pub source: Box<dyn Read + Send>,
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
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
