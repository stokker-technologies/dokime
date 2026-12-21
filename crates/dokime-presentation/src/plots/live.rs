// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Revision checks and incremental column updates for one watched plot.

use super::coordinate;
use dokime_protocol::host::plots::*;

#[derive(Default)]
pub struct LivePlot {
    held: Option<PlotEnvelope>,
    append_id: Option<u64>,
    revision: u64,
    buckets: std::collections::BTreeMap<i64, PlotFrame>,
    waiting: Option<u64>,
    behind: Option<(u64, u64)>,
    pub error: Option<String>,
    pub dropped: u64,
    pub statistics_pending: bool,
}

impl LivePlot {
    pub fn append_id(&self) -> Option<u64> {
        self.append_id
    }

    /// Statistics and status updates do not change the plotted columns.
    pub fn data_revision(&self) -> u64 {
        self.revision
    }

    pub fn lag(&mut self, behind_ms: u64, now_ms: u64) {
        if behind_ms > 0 {
            self.behind = Some(((behind_ms.saturating_add(500) / 1000).max(1), now_ms))
        } else if self.behind.is_some_and(|(_, at)| now_ms.saturating_sub(at) >= 5000) {
            self.behind = None
        }
    }
    pub fn label(&self, now_ms: u64, reconnecting: bool) -> Option<String> {
        if self.held.is_none() {
            if self.error.is_some() {
                return Some("Plot Unavailable".into());
            }
            return Some(self.waiting.map_or_else(
                || "Waiting for Samples".into(),
                |at| format!("Waiting for Data · {} s", now_ms.saturating_sub(at).saturating_add(500) / 1000),
            ));
        }
        if reconnecting {
            return Some("Stale · Retrying".into());
        }
        if self.error.is_some() {
            return Some("Stale".into());
        }
        self.behind.map(|(s, _)| format!("Behind by {s} s"))
    }

    pub fn apply(&mut self, update: PlotStreamUpdate, now_ms: u64) -> Result<(), &'static str> {
        use PlotStreamKind::*;
        let kind = update.kind();
        let mut next = update.envelope.ok_or("Missing plot envelope")?;
        if self.held.as_ref().is_some_and(|e| e.plot_id != next.plot_id) {
            return Err("Wrong plot");
        }
        if kind == Unspecified && next.payload.is_none() {
            if self.held.is_none() {
                self.waiting.get_or_insert(now_ms);
            }
            return Ok(());
        }
        if kind == Error {
            self.error = Some(next.warnings.into_iter().next().unwrap_or_else(|| "Plot stream returned an error.".into()));
            self.statistics_pending = false;
            return Ok(());
        }
        let previous = self.held.as_mut().filter(|e| e.epoch == next.epoch && e.selection == next.selection);
        if kind != Snapshot && previous.as_ref().is_none_or(|e| e.revision >= next.revision) {
            self.dropped += 1;
            return Ok(());
        }
        let data = next.payload.as_mut().ok_or("Missing plot payload")?;
        let pending = data.statistics.is_none();
        let replaced = matches!(kind, Snapshot | Replace) || !data.replaced_buckets.is_empty();
        match kind {
            Snapshot | Replace => {
                if pending
                    && let Some(old) = previous.and_then(|e| e.payload.as_mut())
                    && data.series.iter().map(|s| &s.key).eq(old.series.iter().map(|s| &s.key))
                {
                    data.statistics = std::mem::take(&mut old.statistics)
                }
                self.buckets.clear();
                self.held = Some(next)
            }
            Delta | Statistics => {
                let held = previous.ok_or("Missing snapshot")?;
                let base = held.payload.as_mut().ok_or("Missing base payload")?;
                if kind == Delta {
                    let delta = data.frame.take().ok_or("Missing delta frame")?;
                    let frame = base.frame.as_mut().ok_or("Missing base frame")?;
                    if delta.series.len() != frame.series.len() || delta.mode.is_some() && delta.mode != frame.mode {
                        return Err("Changed frame layout");
                    }
                    let aligned = frame.mode() == PlotCartesianMode::Aligned;
                    for c in &delta.series {
                        let n = c.y.len();
                        if (if aligned { delta.time.len() } else { c.x.len() }) != n
                            || [c.instants.len(), c.color.len(), c.totals.len()].iter().any(|&len| len != 0 && len != n)
                        {
                            return Err("Mismatched delta columns");
                        }
                    }
                    if data.replaced_buckets.is_empty() {
                        append(frame, delta);
                    } else {
                        let width = data
                            .bucket_width_s
                            .or(base.bucket_width_s)
                            .filter(|v| v.is_finite() && *v > 0.)
                            .ok_or("Missing bucket width")?;
                        if base.bucket_width_s.is_some_and(|w| w != width) || data.replaced_buckets.iter().any(|x| !x.is_finite()) {
                            return Err("Invalid bucket grid");
                        }
                        base.bucket_width_s = Some(width);
                        for &start in &data.replaced_buckets {
                            let mut chunk = PlotFrame::default();
                            extend_range(&mut chunk, &delta, start, start + width, aligned);
                            self.buckets.insert(nanos(start), chunk);
                        }
                    }
                    if !data.series.is_empty() {
                        base.series = std::mem::take(&mut data.series)
                    }
                    base.bucket_window = data.bucket_window.or(base.bucket_window);
                    base.markers.append(&mut data.markers);
                    base.generated_at = std::mem::take(&mut data.generated_at);
                }
                if !pending || kind == Statistics {
                    base.statistics = std::mem::take(&mut data.statistics)
                }
                held.revision = next.revision;
                held.warnings = next.warnings;
                if next.diagnostics.is_some() {
                    held.diagnostics = next.diagnostics
                }
            }
            _ => return Err("Unknown update"),
        }
        if kind != Statistics {
            self.revision += 1;
            if replaced {
                use std::hash::{DefaultHasher, Hash, Hasher};
                use std::sync::atomic::{AtomicU64, Ordering};
                // A restarted watch can replace a snapshot at the very same host revision.
                static GENERATION: AtomicU64 = AtomicU64::new(0);
                let e = self.held.as_ref().ok_or("Missing snapshot")?;
                let mut hash = DefaultHasher::new();
                (&e.plot_id, &e.epoch, &e.selection, GENERATION.fetch_add(1, Ordering::Relaxed)).hash(&mut hash);
                self.append_id = Some(hash.finish());
            }
        }
        self.statistics_pending = pending && kind != Statistics;
        self.waiting = None;
        self.error = None;
        Ok(())
    }

    /// Only flatten dirty buckets when a reader actually requests contiguous prost columns.
    pub fn envelope(&mut self) -> Option<&PlotEnvelope> {
        let held = self.held.as_mut()?;
        if !self.buckets.is_empty() {
            let base = held.payload.as_mut()?;
            let frame = base.frame.as_mut()?;
            let aligned = frame.mode() == PlotCartesianMode::Aligned;
            let width = base.bucket_width_s?;
            let mut merged = PlotFrame {
                mode: frame.mode,
                x_domain: frame.x_domain,
                y_domain: frame.y_domain,
                signature: std::mem::take(&mut frame.signature),
                ..Default::default()
            };
            let mut from = f64::NEG_INFINITY;
            for (key, chunk) in std::mem::take(&mut self.buckets) {
                let start = key as f64 / 1e9;
                extend_range(&mut merged, frame, from, start, aligned);
                append(&mut merged, chunk);
                from = start + width
            }
            extend_range(&mut merged, frame, from, f64::INFINITY, aligned);
            *frame = merged;
        }
        Some(held)
    }
}
fn nanos(t: f64) -> i64 {
    (t * 1e9).round() as i64
}
fn append(base: &mut PlotFrame, mut delta: PlotFrame) {
    base.time.append(&mut delta.time);
    base.series.resize_with(delta.series.len(), PlotColumn::default);
    for (a, mut b) in base.series.iter_mut().zip(delta.series) {
        a.x.append(&mut b.x);
        a.y.append(&mut b.y);
        a.color.append(&mut b.color);
        a.instants.append(&mut b.instants);
        a.totals.append(&mut b.totals)
    }
    base.point_count += delta.point_count;
    if !delta.signature.is_empty() {
        base.signature = delta.signature
    }
    base.x_domain = delta.x_domain.or(base.x_domain);
    base.y_domain = delta.y_domain.or(base.y_domain)
}
fn extend_range(out: &mut PlotFrame, f: &PlotFrame, from: f64, to: f64, aligned: bool) {
    out.series.resize_with(f.series.len(), PlotColumn::default);
    if from >= to {
        return;
    }
    let time = f.time.partition_point(|&v| v < from)..f.time.partition_point(|&v| v < to);
    if aligned {
        out.time.extend_from_slice(&f.time[time.clone()])
    }
    for (a, b) in out.series.iter_mut().zip(&f.series) {
        let range =
            if aligned { time.clone() } else { b.x.partition_point(|v| coordinate(v) < from)..b.x.partition_point(|v| coordinate(v) < to) };
        out.point_count += range.len() as u64;
        if let Some(s) = b.x.get(range.clone()) {
            a.x.extend_from_slice(s)
        }
        if let Some(s) = b.y.get(range.clone()) {
            a.y.extend_from_slice(s)
        }
        if let Some(s) = b.instants.get(range.clone()) {
            a.instants.extend_from_slice(s)
        }
        if let Some(s) = b.color.get(range.clone()) {
            a.color.extend_from_slice(s)
        }
        if let Some(s) = b.totals.get(range) {
            a.totals.extend_from_slice(s)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn update(kind: PlotStreamKind, revision: u64, time: Vec<f64>, replaced_buckets: Vec<f64>) -> PlotStreamUpdate {
        let y = time.iter().map(|&t| NullableNumber { value: Some(t) }).collect();
        let frame = PlotFrame {
            mode: Some(PlotCartesianMode::Aligned as i32),
            series: vec![PlotColumn { y, ..Default::default() }],
            time,
            ..Default::default()
        };
        let payload = PlotPayload {
            frame: Some(frame),
            bucket_width_s: Some(1.),
            replaced_buckets,
            ..Default::default()
        };
        PlotStreamUpdate {
            kind: kind as i32,
            envelope: Some(PlotEnvelope {
                revision,
                payload: Some(payload),
                ..Default::default()
            }),
        }
    }
    #[test]
    fn only_appends_preserve_trajectory_identity() {
        use PlotStreamKind::*;
        let mut p = LivePlot::default();
        p.apply(update(Snapshot, 1, vec![0.], vec![]), 0).unwrap();
        let first = p.append_id().unwrap();
        p.apply(update(Delta, 2, vec![1.], vec![]), 0).unwrap();
        let revision = p.data_revision();
        p.apply(update(Statistics, 3, vec![], vec![]), 0).unwrap();
        assert_eq!(p.data_revision(), revision);
        assert_eq!(p.append_id(), Some(first));
        for (revision, kind) in [(4, Delta), (5, Replace), (5, Snapshot)] {
            let old = p.append_id();
            p.apply(update(kind, revision, vec![0.5], vec![0.]), 0).unwrap();
            assert_ne!(p.append_id(), old);
        }
    }

    #[test]
    fn revisions_and_dirty_buckets() {
        let mut p = LivePlot::default();
        p.apply(update(PlotStreamKind::Snapshot, 0, vec![0., 1., 2.], vec![]), 0).unwrap();
        p.apply(update(PlotStreamKind::Delta, 1, vec![3.], vec![]), 0).unwrap();
        p.apply(update(PlotStreamKind::Delta, 1, vec![4.], vec![]), 0).unwrap();
        p.apply(update(PlotStreamKind::Delta, 2, vec![1.5], vec![1.]), 0).unwrap();
        assert_eq!(p.dropped, 1);
        let frame = p.envelope().unwrap().payload.as_ref().unwrap().frame.as_ref().unwrap();
        assert_eq!(frame.time, [0., 1.5, 2., 3.]);
        assert_eq!(frame.series[0].y[1].value, Some(1.5));
        p.lag(50, 0);
        p.lag(0, 4999);
        assert_eq!(p.label(4999, false).as_deref(), Some("Behind by 1 s"));
        p.lag(0, 5000);
        assert_eq!(p.label(5000, false), None)
    }
}
