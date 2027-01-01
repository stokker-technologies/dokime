// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! What the usage statistics need from the window: which test runs completed, and when to ask.

use super::Shell;
use crate::{client, native_session::BackendOwnership};
use dokime_client_internal::{CycleSummary, ExecutionDetail, ExecutionState};
use dokime_protocol::{host::execution_outcome::Attribution, model::Termination};
use gpui_kit::{Context, Window, component::WindowExt};
use std::collections::{HashMap, HashSet};

/// Which test runs of this session were counted already.
#[derive(Default)]
pub(super) struct Runs {
    /// How many runs of each cycle had ended when they were last read.
    ended: HashMap<String, u64>,
    counted: HashSet<String>,
}

impl Runs {
    /// The cycles in which a run ended since the last call.
    fn changed<'a>(&mut self, cycles: impl Iterator<Item = &'a CycleSummary>) -> Vec<String> {
        let ended = cycles.map(|c| (c.cycle_id.clone(), c.execution_count.saturating_sub(c.running_count + c.queued_count))).collect();
        let before = std::mem::replace(&mut self.ended, ended);
        self.ended.iter().filter(|(id, ended)| **ended > before.get(*id).copied().unwrap_or_default()).map(|(id, _)| id.clone()).collect()
    }

    /// How many of `executions` completed at or after `since` and were not counted before.
    fn completed(&mut self, executions: &[ExecutionDetail], since: i64) -> usize {
        let completed = executions.iter().filter(|e| ran_to_the_end(e) && e.finished_at.as_ref().is_some_and(|at| at.seconds >= since));
        let summaries = completed.filter_map(|execution| execution.summary.as_ref()).filter(|s| s.state() != ExecutionState::Open);
        summaries.filter(|summary| self.counted.insert(summary.execution_id.clone())).count()
    }
}

/// Whether the run finished by itself, whatever it found. A stopped, crashed or imported one did not.
fn ran_to_the_end(execution: &ExecutionDetail) -> bool {
    match execution.outcome.as_ref().and_then(|outcome| outcome.attribution.as_ref()) {
        Some(Attribution::Evaluated(_)) => true,
        Some(Attribution::NotEvaluated(outcome)) => outcome.termination() == Termination::Completed,
        Some(Attribution::Declared(_)) | None => false,
    }
}

impl Shell {
    /// Counts the test runs that completed on this app's own host; another host's runs may be counted there.
    pub(super) fn count_runs(&mut self, cx: &mut Context<Self>) {
        let settings = self.settings.read(cx);
        let Some(usage) = settings.statistics.usage.clone() else { return };
        let session = self.session.read(cx);
        let local = matches!(session.status.ownership, BackendOwnership::OwnedLocal);
        let (true, Some(since), Some(host)) = (local, settings.statistics.since.get(), session.client.clone()) else {
            self.runs = Runs::default();
            return;
        };
        let changed = self.runs.changed(self.cycles.read(cx).value.iter().flatten());
        for cycle in changed {
            let host = host.clone();
            let read = async move { crate::cycle::data::executions(&host, &cycle, String::new(), vec![]).await };
            let usage = usage.clone();
            client::unary(cx, read, move |this, result, _| match result {
                Ok(executions) => (0..this.runs.completed(&executions, since)).for_each(|_| usage.count()),
                Err(error) => tracing::debug!(%error, "Count completed runs"),
            })
            .detach();
        }
    }

    /// Asks once, from the second start on, when the app is ready and nothing else is open.
    pub(super) fn ask_usage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self.settings.read(cx);
        let open =
            settings.statistics.returning && settings.statistics.unavailable().is_none() && settings.personal.usage_statistics.is_none();
        if self.asked || !open || self.session.read(cx).client.is_none() || window.has_active_dialog(cx) {
            return;
        }
        self.asked = true;
        let settings = self.settings.clone();
        window.defer(cx, move |window, cx| crate::usage::ask(settings, window, cx));
    }
}

#[cfg(test)]
mod tests;
