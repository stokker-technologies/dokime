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

/// How Often a Stream or Mirror Passes Over Its Source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Interval {
    Every(Duration),
    /// Read From This Plugin Duration Setting When the Capture Starts.
    Setting(String),
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Context {
    /// Copy the Selected Source Files Once, as They Are Now, Into Complete Artifacts Under `output`.
    pub async fn copy(&self, source: Source, output: impl Into<String>) -> Result<CaptureResult> {
        let reply = self.host().files.captures.copy(source, output.into()).await?;
        Ok(result(reply.artifacts, reply.gaps))
    }

    /// Append Each Selected File Into One Growing Artifact: Files Present Now From Their End, Later Files From Their Start.
    pub async fn stream(&self, source: Source, output: impl Into<String>, interval: impl Into<Interval>) -> Result<Capture> {
        let output = output.into();
        let interval_ms = self.interval_ms(&output, interval.into()).await?;
        Ok(Capture {
            id: self.host().files.captures.stream(source, output, interval_ms).await?,
        })
    }

    /// Copy the Selection Now, Then Every New or Changed File Whole, Keeping One Artifact per File With Its Latest Version.
    pub async fn mirror(&self, source: Source, output: impl Into<String>, interval: impl Into<Interval>) -> Result<Capture> {
        let output = output.into();
        let interval_ms = self.interval_ms(&output, interval.into()).await?;
        Ok(Capture {
            id: self.host().files.captures.mirror(source, output, interval_ms).await?,
        })
    }

    async fn interval_ms(&self, output: &str, interval: Interval) -> Result<u32> {
        let interval = match interval {
            Interval::Every(interval) => interval,
            Interval::Setting(setting) => self.setting::<Duration>(&setting).await?,
        };
        u32::try_from(interval.as_millis()).map_err(|_| Error::Invalid(format!("Start Capture {output}: Supply an Interval Below 49 Days")))
    }
}

impl From<Duration> for Interval {
    fn from(interval: Duration) -> Self {
        Self::Every(interval)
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
