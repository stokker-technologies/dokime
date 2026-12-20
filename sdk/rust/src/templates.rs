/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Template Authoring Surface

/* === Modules === */

/* === Re-Exports === */

pub use crate::capture::{Capture, Interval};
pub use crate::client::queries::{RecordRow, SampleRow};
pub use crate::context::{Context, RecordsQuery, StatisticsQuery};
pub use crate::follow::{BinaryObserver, Bytes, Line, LogMatch, TextObserver};
pub use crate::inputs::File;
pub use crate::operation::Handler;
pub use crate::prompt::{Prompt, Question};
pub use crate::record::Record;
pub use crate::stream::{Observer, Producer, Sampling, Stream, WindowObserver};
pub use crate::template::{Criterion, Materializer, Step, Template, TemplateParameters, TemplateRecord, TemplateStream};
pub use crate::{CaptureGapReason, Source};

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;

// Third Party Imports

// Local Imports
use crate::model::Section;
use crate::{Card, ReadCut, Statistics, Value};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Default)]
pub struct StatisticsReadOptions {
    pub at: Option<ReadCut>,
}

#[derive(Clone, PartialEq)]
pub struct StatisticsSnapshot {
    pub value: Option<Statistics>,
    pub at: Option<ReadCut>,
}

pub struct PromptAnswer {
    pub accepted: bool,
    pub action: String,
    pub values: HashMap<String, Value>,
}

/// One Artifact a Capture Wrote Into Its Execution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedArtifact {
    pub artifact: String,
    pub size_bytes: u64,
}

/// Bytes a Capture Could Not Take: Where the Source File Stopped Continuing and Why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureGap {
    pub path: String,
    pub offset: u64,
    pub reason: CaptureGapReason,
}

/// The Artifacts a Capture Wrote and the Gaps It Met.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CaptureResult {
    pub artifacts: Vec<CapturedArtifact>,
    pub gaps: Vec<CaptureGap>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Environment {
    pub backend_pid: u32,
    pub in_step: bool,
}

#[derive(Default)]
pub struct RecordAppendOptions {
    pub request_id: Option<String>,
}

#[derive(Default)]
pub struct ProgressSetOptions {
    pub request_id: Option<String>,
}

#[derive(Default)]
pub struct LogAppendOptions {
    pub request_id: Option<String>,
}

#[derive(Default)]
pub struct TraceabilitySetOptions {
    pub request_id: Option<String>,
    pub label: String,
    pub source: String,
    pub unit: String,
    /// The heading the entry is shown under.
    pub section: String,
}

#[derive(Default)]
pub struct DocumentAppendOptions {
    pub request_id: Option<String>,
}

/* === Enums === */

pub enum DocumentPart {
    Section(Box<Section>),
    Card(Box<Card>),
}

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
