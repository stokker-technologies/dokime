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
pub use crate::follow::{BinaryObserver, Bytes, Line, LogHits, LogMatch, TextObserver};
pub use crate::inputs::File;
pub use crate::operation::Handler;
pub use crate::prompt::{Prompt, Question};
pub use crate::rows::{Named, Record, RecordType, Row, Stream};
pub use crate::stream::{Observer, ObserverType, Producer, Rows, Schedule, Streams, WindowObserver};
pub use crate::template::{Case, Criterion, Materializer, Step, StepSelector, Template, TemplateParameters, TemplateStream};
pub use crate::{CaptureGapReason, Source};

/* === Imports === */

// Standard Library Imports
use std::{collections::HashMap, time::Duration};

// Third Party Imports
use prost_types::Timestamp;

// Local Imports
use crate::model::Section;
use crate::{Card, ReadCut, Statistics, Value};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// When a call's samples were taken, as in `SampleTimes { interval: Duration::from_micros(1), ..Default::default() }`.
#[derive(Clone, Copy, Debug, Default)]
pub struct SampleTimes {
    /// The time from one sample to the next; only a single sample does without it.
    pub interval: Duration,
    /// The first sample's time. Without it the last sample lands now, or the first follows the stream's last one if that
    /// is later.
    pub start: Option<Timestamp>,
}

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
pub struct TraceabilitySetOptions {
    pub label: String,
    pub source: String,
    pub unit: String,
    /// The heading the entry is shown under.
    pub section: String,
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
