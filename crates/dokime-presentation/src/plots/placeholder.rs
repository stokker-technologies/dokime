// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! What a plot shows in place of its drawing, the same in the app and the report.

/// The state behind a plot's placeholder, which sets its colour and whether it spins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placeholder {
    /// The first read has not answered yet.
    Loading,
    /// The run is live and its sources have not published samples yet.
    Waiting,
    /// The run has ended without samples for this plot.
    NoData,
    /// The plot cannot be drawn; the text says why.
    Failed,
}

impl Placeholder {
    /// Whether the state is still moving, so it shows a spinner.
    pub fn busy(self) -> bool {
        matches!(self, Self::Loading | Self::Waiting)
    }
}

/// The placeholder for a plot whose read gave `label` (`None` before the first answer), in a run
/// that is `live` or has ended.
pub fn placeholder(label: Option<&str>, live: bool) -> (Placeholder, String) {
    match label {
        None => (Placeholder::Loading, "Loading Plot".into()),
        Some("Waiting for Samples") if live => (Placeholder::Waiting, "Waiting for Samples".into()),
        Some("Waiting for Samples") => (Placeholder::NoData, "No Data".into()),
        Some(text) => (Placeholder::Failed, text.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ended_runs_have_no_data_rather_than_waiting() {
        assert_eq!(placeholder(Some("Waiting for Samples"), false), (Placeholder::NoData, "No Data".into()));
        assert_eq!(placeholder(Some("Waiting for Samples"), true).0, Placeholder::Waiting);
        assert!(placeholder(None, true).0.busy());
        assert_eq!(placeholder(Some("Plot Unavailable"), true).0, Placeholder::Failed);
    }
}
