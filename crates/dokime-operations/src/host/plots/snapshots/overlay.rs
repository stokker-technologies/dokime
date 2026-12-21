/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Cycle Plot Runs

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use harmos_protocol::model::{History, Position, ReadCut};
use prost::Message;
use sha2::{Digest, Sha256};

// Local Imports
use crate::host::documents::current::{run_label, template_id};
use crate::{Error, Result};
use dokime_protocol::host::plots::{PlotCartesianMode, PlotEnvelope, PlotFrame, PlotRequest, plot_analysis_result::Kind};
use dokime_protocol::model::{EvidenceScope, ExpressionSource, PlotKind, RecordContracts, value};
use dokime_storage::{CycleRow, Store};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Default)]
pub(super) struct Overlay {
    pub labels: Vec<String>,
    revision: u64,
    warnings: Vec<String>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Overlay {
    pub fn expand(store: &Store, request: &PlotRequest, rows: &[CycleRow], points: u64, work: &mut Vec<PlotRequest>) -> Result<Self> {
        let scope = request.scope.as_ref().unwrap();
        if request.pareto || matches!(request.plot_type(), PlotKind::Pie | PlotKind::Contour | PlotKind::GridChart | PlotKind::HeatStrip) {
            return Err(Error::Invalid("Query Plot: Select One Execution for This Plot Kind".into()));
        }
        let mut overlay = Self::default();
        let sources = request.sources();
        let runs = members(rows, scope, request.at.as_ref()).collect::<Vec<_>>();
        if request.at.as_ref().is_some_and(|at| !at.revisions.is_empty() || at.positions.len() != runs.len()) {
            return Err(Error::Invalid("Query Plot: Refresh the Document's Run Positions".into()));
        }
        let start = work.len();
        let mut base = request.clone();
        base.at = None;
        if base.series_by.as_deref() == Some("Run") {
            base.series_by = None;
        }
        'runs: for (ordinal, row) in runs {
            let execution = &row.snapshot.execution;
            let id = &execution.identifier;
            let history = History {
                store: store.identity().into(),
                epoch: id.clone(),
            };
            let frontier = store.accepted_frontier(id)?;
            let sequence = if let Some(at) = &request.at {
                at.positions
                    .iter()
                    .find(|position| position.history.as_ref() == Some(&history) && position.sequence <= frontier)
                    .ok_or_else(|| Error::Invalid("Query Plot: Refresh the Document's Evidence Cut for This Backend".into()))?
                    .sequence
            } else {
                frontier
            };
            overlay.revision = overlay.revision.max(sequence);
            let label = run_label(execution, &row.label, ordinal)?;
            let catalog = store.frozen_catalog(&execution.catalog)?;
            for &source in &sources {
                let missing = match source {
                    ExpressionSource::Stream(id) => !catalog.declarations.streams.iter().any(|stream| stream.id == id),
                    ExpressionSource::Record(id) => {
                        let mut found = false;
                        for section in
                            catalog.declarations.sections.iter().filter(|section| section.r#type == "dokime.model.v1.RecordContracts")
                        {
                            found |= RecordContracts::decode(section.payload.as_slice())?
                                .records
                                .iter()
                                .any(|record| record.metadata.as_ref().is_some_and(|metadata| metadata.identifier == id));
                        }
                        !found
                    }
                };
                if missing {
                    let (kind, name) = match source {
                        ExpressionSource::Stream(id) => ("Stream", id),
                        ExpressionSource::Record(id) => ("Record", id),
                    };
                    overlay.warnings.push(format!("{label}: Select a Run Whose Frozen Catalog Declares {kind} {name}"));
                    continue 'runs;
                }
            }
            let mut run = base.clone();
            run.scope.as_mut().unwrap().execution_id = Some(id.clone());
            run.at = Some(ReadCut {
                positions: vec![Position { history: Some(history), sequence }],
                revisions: Vec::new(),
            });
            work.push(run);
            overlay.labels.push(label);
        }
        let count = overlay.labels.len() as u64;
        if let Some(share) = points.checked_div(count) {
            let minimum = if request.plot_type() == PlotKind::Xy { 1 } else { 4 };
            if share < minimum {
                return Err(Error::Bound(format!("Query Plot: Allow at Least {minimum} Points per Run or Select Fewer Runs")));
            }
            for (index, run) in work[start..].iter_mut().enumerate() {
                run.max_points = Some(share + u64::from((index as u64) < points % count));
            }
        }
        Ok(overlay)
    }

    pub fn merge(self, request: &PlotRequest, epoch: &str, output: &mut impl Iterator<Item = PlotEnvelope>) -> Result<PlotEnvelope> {
        let mut merged = PlotEnvelope {
            plot_id: request.plot_id.clone().unwrap_or_else(|| request.stream.clone()),
            epoch: epoch.into(),
            revision: self.revision,
            warnings: self.warnings,
            ..Default::default()
        };
        let payload = merged.payload.get_or_insert_default();
        let diagnostics = merged.diagnostics.get_or_insert_default();
        for (index, label) in self.labels.iter().enumerate() {
            let envelope = output.next().unwrap();
            let mut run = envelope.payload.unwrap();
            let counts = envelope.diagnostics.unwrap();
            merged.warnings.extend(envelope.warnings.into_iter().map(|warning| format!("{label}: {warning}")));
            diagnostics.series_count += counts.series_count;
            diagnostics.point_count += counts.point_count;
            diagnostics.raw_point_count += counts.raw_point_count;
            diagnostics.examined_rows += counts.examined_rows;
            diagnostics.downsampled |= counts.downsampled;
            diagnostics.max_points += counts.max_points;
            diagnostics.window_s = counts.window_s;
            diagnostics.resolution_nanos = diagnostics.resolution_nanos.max(counts.resolution_nanos);
            super::list::name_series(&mut run, |key| format!("{key}/{label}"), |name| format!("{name} · {label}"));
            for marker in &mut run.markers {
                marker.label.push_str(&format!(" · {label}"));
            }
            if index == 0 {
                *payload = run;
                continue;
            }
            payload.series.extend(run.series);
            if let Some(table) = run.statistics {
                if let Some(statistics) = &mut payload.statistics {
                    statistics.rows.extend(table.rows);
                } else {
                    payload.statistics = Some(table);
                }
            }
            payload.markers.extend(run.markers);
            payload.generated_at = run.generated_at;
            if let (Some(a), Some(b)) = (&mut payload.bucket_window, run.bucket_window) {
                a.from = a.from.min(b.from);
                a.to = a.to.max(b.to);
            }
            if let (Some(frame), Some(next)) = (&mut payload.frame, run.frame) {
                frame.series.extend(next.series);
                frame.point_count += next.point_count;
            }
            if let Some(next) = run.analysis.and_then(|a| a.result).and_then(|r| r.kind) {
                match (payload.analysis.as_mut().and_then(|a| a.result.as_mut()).and_then(|r| r.kind.as_mut()), next) {
                    (Some(Kind::Histogram(a)), Kind::Histogram(b)) => a.series.extend(b.series),
                    (Some(Kind::BoxPlot(a)), Kind::BoxPlot(b)) => {
                        a.series.extend(b.series);
                        a.total += b.total;
                    }
                    (Some(Kind::SigmaInterval(a)), Kind::SigmaInterval(b)) => a.series.extend(b.series),
                    _ => return Err(Error::Invalid("Query Plot: Select Matching Analyses Across Runs".into())),
                }
            }
        }
        payload.max_points = diagnostics.max_points;
        payload.series_by = Some("Run".into());
        payload.run_started_at = None;
        if matches!(request.plot_type(), PlotKind::TimeSeries | PlotKind::Unspecified) {
            payload.x_key = "elapsed_s".into();
        }
        if let Some(frame) = &mut payload.frame {
            finish_frame(frame, request.plot_type)?;
        }
        Ok(merged)
    }
}

/* === Public Functions === */

pub(super) fn members<'a>(
    rows: &'a [CycleRow], scope: &'a EvidenceScope, at: Option<&'a ReadCut>,
) -> impl Iterator<Item = (usize, &'a CycleRow)> {
    rows.iter().enumerate().filter(move |(_, row)| {
        let execution = &row.snapshot.execution;
        template_id(execution).is_some_and(|id| Some(id) == scope.template_id.as_deref())
            && scope.case_id.as_ref().is_none_or(|id| *id == row.case_id)
            && at.is_none_or(|at| {
                at.positions.iter().any(|position| position.history.as_ref().is_some_and(|history| history.epoch == execution.identifier))
            })
    })
}

pub(super) fn finish_frame(frame: &mut PlotFrame, kind: i32) -> Result<()> {
    if matches!(PlotKind::try_from(kind), Ok(PlotKind::TimeSeries | PlotKind::Unspecified))
        && let Some(first) = frame.series.first()
        && frame.series.iter().all(|column| column.x == first.x)
    {
        frame.time = first
            .x
            .iter()
            .map(|value| match value.kind {
                Some(value::Kind::Number(value)) => Ok(value),
                _ => Err(Error::Invalid("Read Time Series: Restore Its Numeric Source-Time Axis".into())),
            })
            .collect::<Result<Vec<_>>>()?;
        frame.mode = Some(PlotCartesianMode::Aligned as i32);
        for column in &mut frame.series {
            column.x.clear();
        }
    }
    frame.signature = Sha256::digest(frame.encode_to_vec()).iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(())
}

/* === Private Functions === */

/* === Tests === */
