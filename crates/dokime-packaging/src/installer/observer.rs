/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    fmt,
    time::{Duration, Instant},
};

// Third Party Imports

// Local Imports
use super::Error;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Work Running Inside a Stage That Has Not Completed.
pub struct Activity {
    pub stage: Stage,
    pub detail: String,
    /// Absent When the Work Starts, Then Present on Every Received Chunk of a Download.
    pub transfer: Option<Transfer>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transfer {
    pub received: u64,
    pub total: Option<u64>,
}

pub struct Step {
    pub stage: Stage,
    pub details: Vec<String>,
    pub duration: Duration,
    pub failed: bool,
}

#[derive(Default)]
pub struct Observer<'a> {
    report: Option<&'a mut (dyn FnMut(Event) + Send)>,
    active: Option<(Stage, Instant)>,
}

/* === Enums === */

pub enum Event {
    Active(Activity),
    Finished(Step),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Manifest,
    Kit,
    Appearance,
    Plugins,
    Bundle,
    Sign,
    Output,
}

/* === Traits === */

/* === Implementations === */

impl fmt::Display for Transfer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let megabytes = |bytes: u64| bytes as f64 / 1_000_000.0;
        match self.total {
            Some(total) => write!(formatter, "{:.1} of {:.1} MB", megabytes(self.received), megabytes(total)),
            None => write!(formatter, "{:.1} MB", megabytes(self.received)),
        }
    }
}

impl<'a> Observer<'a> {
    pub fn new(report: &'a mut (dyn FnMut(Event) + Send)) -> Self {
        Self { report: Some(report), active: None }
    }

    pub(super) fn begin(&mut self, stage: Stage) {
        self.active = Some((stage, Instant::now()));
    }

    pub(super) fn activity(&mut self, detail: &str, transfer: Option<Transfer>) {
        if let Some((stage, _)) = self.active
            && let Some(report) = &mut self.report
        {
            report(Event::Active(Activity {
                stage,
                detail: detail.to_owned(),
                transfer,
            }));
        }
    }

    pub(super) fn complete(&mut self, details: Vec<String>) {
        self.emit(details, false);
    }

    pub(super) fn failed(&mut self, error: &Error) {
        self.emit(vec![error.to_string()], true);
    }

    fn emit(&mut self, details: Vec<String>, failed: bool) {
        if let Some((stage, started)) = self.active.take()
            && let Some(report) = &mut self.report
        {
            report(Event::Finished(Step {
                stage,
                details,
                duration: started.elapsed(),
                failed,
            }));
        }
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
