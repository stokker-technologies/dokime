/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Captures of Source Files Into Execution Artifacts

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::time::Duration;

// Third Party Imports

// Local Imports
use crate::context::{self, Context};
use crate::operation::FutureResult;
use crate::templates::{CaptureGap, CaptureResult, CapturedArtifact};
use crate::{Error, Result, Source, wire};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// A Running Stream or Mirror; Any Later Handler of Its Execution Stops It, Otherwise the Execution's End Does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capture {
    id: u64,
}

/// A Stream or Mirror That Starts When Awaited, Passing Every Second Unless Told Otherwise.
#[must_use = "Await the Capture to Start It"]
pub struct CaptureStart<'a> {
    context: &'a Context,
    mode: Mode,
    source: Source,
    output: String,
    interval: Duration,
    interval_setting: String,
}

/* === Enums === */

enum Mode {
    Stream,
    Mirror,
}

/* === Traits === */

/* === Implementations === */

impl Context {
    /// Copy the Selected Source Files Once, as They Are Now, Into Complete Artifacts Under `output`.
    pub async fn copy(&self, source: Source, output: impl Into<String>) -> Result<CaptureResult> {
        let reply = self.host().files.captures.copy(source, output.into()).await?;
        Ok(result(reply.artifacts, reply.gaps))
    }

    /// Append Each Selected File Into One Growing Artifact: Files Present Now From Their End, Later Files From Their Start.
    pub fn stream(&self, source: Source, output: impl Into<String>) -> CaptureStart<'_> {
        CaptureStart::new(self, Mode::Stream, source, output.into())
    }

    /// Copy the Selection Now, Then Every New or Changed File Whole as a New Artifact, Keeping Every Version.
    pub fn mirror(&self, source: Source, output: impl Into<String>) -> CaptureStart<'_> {
        CaptureStart::new(self, Mode::Mirror, source, output.into())
    }
}

impl<'a> CaptureStart<'a> {
    fn new(context: &'a Context, mode: Mode, source: Source, output: String) -> Self {
        Self {
            context,
            mode,
            source,
            output,
            interval: Duration::from_secs(1),
            interval_setting: String::new(),
        }
    }

    /// Pass Over the Source at This Interval.
    pub fn interval(mut self, interval: Duration) -> Self {
        self.interval = interval;
        self
    }

    /// Take the Interval From This Plugin Duration Setting Instead.
    pub fn interval_setting(mut self, setting: impl Into<String>) -> Self {
        self.interval_setting = setting.into();
        self
    }
}

impl<'a> IntoFuture for CaptureStart<'a> {
    type Output = Result<Capture>;
    type IntoFuture = FutureResult<'a, Capture>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let interval = match self.interval_setting.as_str() {
                "" => self.interval,
                setting => self.context.duration_setting(setting).await?,
            };
            let interval_ms = u32::try_from(interval.as_millis())
                .map_err(|_| Error::Invalid(format!("Start Capture {}: Supply an Interval Below 49 Days", self.output)))?;
            let captures = self.context.host().files.captures;
            let id = match self.mode {
                Mode::Stream => captures.stream(self.source, self.output, interval_ms).await?,
                Mode::Mirror => captures.mirror(self.source, self.output, interval_ms).await?,
            };
            Ok(Capture { id })
        })
    }
}

impl Capture {
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Take a Final Pass and Stop; the Running Template Handler Carries the Call.
    pub async fn stop(&self) -> Result<CaptureResult> {
        let context = context::current()
            .ok_or_else(|| Error::Invalid("Stop Capture: Call From a Template Handler of the Capturing Execution".into()))?;
        let reply = context.host().files.captures.stop(self.id).await?;
        Ok(result(reply.artifacts, reply.gaps))
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn result(artifacts: Vec<wire::model::CapturedArtifact>, gaps: Vec<wire::model::CaptureGap>) -> CaptureResult {
    CaptureResult {
        artifacts: artifacts
            .into_iter()
            .map(|artifact| CapturedArtifact {
                artifact: artifact.artifact,
                size_bytes: artifact.size_bytes,
            })
            .collect(),
        gaps: gaps
            .into_iter()
            .map(|gap| CaptureGap {
                reason: gap.reason(),
                path: gap.path,
                offset: gap.offset,
            })
            .collect(),
    }
}

/* === Tests === */
