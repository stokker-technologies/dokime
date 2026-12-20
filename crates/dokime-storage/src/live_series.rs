/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Live Plot Series: an Open Execution Field's Time Cells, Advanced Only by the Rows Saved Since Their Last Read

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeMap, HashMap, btree_map::Entry};
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex, MutexGuard};

// Third Party Imports
use harmos_query::{Grid as Histogram, Number, Point, Totals};
use prost::Message;

// Local Imports
use crate::plot_windows;
use crate::stream_windows::{self, WindowBins};
use crate::telemetry::aggregates::NumericSummary;
use crate::telemetry::previews::{self, Bucket};
use crate::{Error, NumericWindow, Result, Store};
use dokime_protocol::host::plots::{PlotColumn, PlotHistogramSeries, PlotSeriesSummary};
use dokime_protocol::model::Downsample;

/* === Constants === */

/// Live Series a Host Keeps; the Least Recently Read Goes First.
const SERIES: usize = 256;

/// Cell Grids One Series Keeps; the Least Recently Read Goes First.
const GRIDS: usize = 4;

/* === Macros === */

/* === Type Aliases === */

type Key = (String, String, String);
type Shared = Arc<Mutex<Series>>;

/* === Structs === */

/// The Host's Live Series by Execution, Stream and Field.
#[derive(Default)]
pub(crate) struct LiveSeries {
    reads: u64,
    series: HashMap<Key, (u64, Shared)>,
}

/// One Field's Saved Rows Through `through`: Their Source-Time Bounds and the Cell Grids Its Plots Read.
#[derive(Default)]
struct Series {
    through: Option<u64>,
    bounds: Option<(i64, i64)>,
    totals: Totals,
    grids: Vec<Grid>,
    reads: u64,
    folded: Option<Folded>,
}

/// A Projected Field's Totals and Value Histogram Over Its Rows Through `settled`, Which No Later Row Can Change.
struct Folded {
    settled: u64,
    through: u64,
    totals: Totals,
    histogram: Histogram,
    bounds: Option<(i64, i64)>,
}

/// Power-of-Two Time Cells Holding Every Value From `floor` On; With `totals`, Each Cell Also Totals Its Values.
#[derive(Clone)]
struct Grid {
    width: i64,
    floor: i64,
    /// Inclusive. An Inactive Grid Stops Growing Even If Other Views Keep Advancing the Series.
    ceiling: i64,
    totals: bool,
    cells: BTreeMap<i64, Cell>,
    read: u64,
}

#[derive(Clone)]
struct Cell {
    bucket: Bucket,
    totals: Totals,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl LiveSeries {
    fn shared(&mut self, key: Key) -> Shared {
        self.reads += 1;
        if let Some((read, shared)) = self.series.get_mut(&key) {
            *read = self.reads;
            return shared.clone();
        }
        if self.series.len() >= SERIES
            && let Some(oldest) = self.series.iter().min_by_key(|(_, (read, _))| *read).map(|(key, _)| key.clone())
        {
            self.series.remove(&oldest);
        }
        let shared = Shared::default();
        self.series.insert(key, (self.reads, shared.clone()));
        shared
    }

    /// Release an Execution's Series Once It Stops Taking Data.
    pub(crate) fn forget(&mut self, execution: &str) {
        self.series.retain(|(identifier, _, _), _| identifier != execution);
    }
}

impl Folded {
    fn push(&mut self, position: u64, time: i64, value: Number) {
        self.totals.push(position, value);
        self.histogram.push(value.float());
        self.bounds = Some(self.bounds.map_or((time, time), |(first, last)| (first.min(time), last.max(time))));
    }
}

impl Grid {
    fn push(&mut self, position: u64, time_ns: i64, value: Number) {
        if time_ns < self.floor || time_ns > self.ceiling {
            return;
        }
        let bucket = Bucket::new(Point { time_ns, position, value: value.float() });
        match self.cells.entry(time_ns.div_euclid(self.width)) {
            Entry::Occupied(mut cell) => {
                let cell = cell.get_mut();
                cell.bucket.merge(&bucket);
                if self.totals {
                    cell.totals.push(position, value);
                }
            }
            Entry::Vacant(cell) => {
                let mut totals = Totals::default();
                if self.totals {
                    totals.push(position, value);
                }
                cell.insert(Cell { bucket, totals });
            }
        }
    }

    /// Merge Every Cell, Including the First Partial One. The Coverage Bounds Stay Exact.
    fn coarsen(&self, width: i64, read: u64) -> Self {
        let ratio = width / self.width;
        let mut cells = BTreeMap::<i64, Cell>::new();
        for (ordinal, cell) in &self.cells {
            match cells.entry(ordinal.div_euclid(ratio)) {
                Entry::Occupied(mut merged) => {
                    let merged = merged.get_mut();
                    merged.bucket.merge(&cell.bucket);
                    merged.totals.merge(&cell.totals);
                }
                Entry::Vacant(merged) => _ = merged.insert(cell.clone()),
            }
        }
        Self {
            width,
            floor: self.floor,
            ceiling: self.ceiling,
            totals: self.totals,
            cells,
            read,
        }
    }
}

impl Store {
    /// A Live Field's Source-Time Bounds Through `through`, After Folding the Rows Saved Since Its Series Last Read;
    /// None When Another Read Already Advanced It Past `through`, Which Then Reads the Rows Itself.
    pub fn live_bounds(&self, execution: &str, stream: &str, field: &str, through: u64) -> Result<Option<Option<(i64, i64)>>> {
        let window = NumericWindow {
            execution,
            stream,
            field,
            after: 0,
            through,
            start_ns: i64::MIN,
            end_ns: i64::MAX,
            bins: NonZeroUsize::MIN,
        };
        // A Projected Field's Bounds Follow Its Projection, So Only Its Fold May Serve Them.
        if self.has_projection(window)? {
            return Ok(self.fold(window)?.map(|folded| folded.bounds));
        }
        let shared = self.live_series(execution, stream, field)?;
        let mut series = lock(&shared)?;
        Ok(self.advance(&mut series, execution, stream, field, through)?.then_some(series.bounds))
    }

    /// A Live Time Series Bucketed From Its Series' Cells, So a Refresh Reads Only the Rows Saved Since the Last One
    /// and the Rows of the Cells the Window Cuts; Equal to the Same Cells Gathered From Every Row at Once. None for a
    /// Window the Cells Cannot Serve: a Step, an Expression, Raw or LTTB Drawing, a Window Within the Point Budget or a
    /// Cut Behind the Series, Which Read Their Rows Instead. An Open Execution's Median Waits for the Seal.
    pub fn live_time_series_window(
        &self, window: NumericWindow<'_>, technique: Downsample, limit: usize,
    ) -> Result<Option<(PlotColumn, PlotSeriesSummary, u64)>> {
        if window.after != 0 || matches!(technique, Downsample::Raw | Downsample::Lttb) || self.has_projection(window)? {
            return Ok(None);
        }
        let boolean = self.boolean_window(window)?;
        let shared = self.live_series(window.execution, window.stream, window.field)?;
        let mut series = lock(&shared)?;
        if !self.advance(&mut series, window.execution, window.stream, window.field, window.through)? {
            return Ok(None);
        }
        let Some((first, last)) = series.bounds else {
            return Ok(None);
        };
        let mut bins = WindowBins::new(&window)?;
        let width = previews::cell(bins.width());
        // A Window Holding Every Value Uses the Running Totals. Other Windows Total Their Cells.
        let whole = window.start_ns <= first && window.end_ns >= last;
        if whole && (boolean || series.totals.count() <= limit as u64) {
            return Ok(None);
        }
        let grid = self.grid(&mut series, window, width, !whole)?;

        // Cells Wholly Inside the Window Come From the Grid; the Cells the Window Cuts Are Gathered From Their Rows.
        let start = i128::from(window.start_ns);
        let (cell, end) = (i128::from(width), i128::from(window.end_ns));
        // No Earlier Row Can Belong to the Leading Cell When the Window Starts at the Field's First Value.
        let low = if first >= window.start_ns { start.div_euclid(cell) } else { (start + cell - 1).div_euclid(cell) };
        let high = if last <= window.end_ns { i128::from(i64::MAX) } else { (end + 1).div_euclid(cell) - 1 };
        let mut cut = Grid {
            width,
            floor: window.start_ns,
            ceiling: window.end_ns,
            totals: !whole,
            cells: BTreeMap::new(),
            read: 0,
        };
        let head = end.min(low * cell - 1);
        let mut ranges = vec![(start, head)];
        if last > window.end_ns {
            ranges.push((start.max((high + 1) * cell).max(head + 1), end));
        }
        for (from, to) in ranges.into_iter().filter(|(from, to)| from <= to) {
            let rows = NumericWindow {
                start_ns: from as i64,
                end_ns: to as i64,
                ..window
            };
            self.numeric_batches(rows, |batch, column| {
                stream_windows::visit_numbers(batch, column, |position, time, value| {
                    cut.push(position, time, value);
                    Ok(())
                })
            })?;
        }
        let grid = &series.grids[grid];
        let inside = (low <= high).then(|| grid.cells.range(low as i64..=high.min(i128::from(i64::MAX)) as i64)).into_iter().flatten();
        let mut totals = Totals::default();
        let mut cells = inside.chain(&cut.cells).collect::<Vec<_>>();
        cells.sort_by_key(|(ordinal, _)| **ordinal);
        for (_, cell) in cells {
            bins.merge(&cell.bucket);
            totals.merge(&cell.totals);
        }
        let moments = NumericSummary::of(if whole { &series.totals } else { &totals })?;
        let count = moments.count;
        if count <= limit as u64 {
            return Ok(None);
        }
        Ok(Some((plot_windows::binned(&bins.finish(), boolean), plot_windows::summary(&moments, &None, boolean)?, count)))
    }

    /// A Live Histogram of a Projected Field Over Every Row, Such as Values at Filtered Records, From Its Fold. Equal
    /// to a Full Read but for the Median, Which Waits for the Seal. None for a Window Narrower Than the Field, a Step,
    /// a Field a Fold Cannot Follow or a Cut Behind Its Series.
    pub fn live_histogram_window(&self, window: NumericWindow<'_>, bins: usize) -> Result<Option<PlotHistogramSeries>> {
        let whole = NumericWindow {
            start_ns: i64::MIN,
            end_ns: i64::MAX,
            ..window
        };
        let Some(folded) =
            self.fold(whole)?.filter(|folded| folded.bounds.is_none_or(|(first, last)| window.start_ns <= first && window.end_ns >= last))
        else {
            return Ok(None);
        };
        Ok(Some(plot_windows::histogram(&NumericSummary::of(&folded.totals)?, &None, Some(&folded.histogram), bins)?))
    }

    /// A Projected Field's Rows Through `window.through`, Folded From the Rows Saved Since Its Series Last Read; Rows
    /// Not Yet Settled Are Read Again Each Time. None for a Field a Fold Cannot Follow or a Cut Behind Its Series.
    fn fold(&self, window: NumericWindow<'_>) -> Result<Option<Folded>> {
        if window.after != 0 || !self.has_projection(window)? {
            return Ok(None);
        }
        let plan = self.projection.lock().map_err(|_| Error::Data("restart after the plot projection lock failed"))?.clone();
        let Some(plan) = plan else { return Ok(None) };
        // One Series per Expression and Filters.
        let mut key = plan.fields.get(window.field).map(Message::encode_to_vec).unwrap_or_default();
        plan.filters.iter().for_each(|filter| key.extend(filter.encode_to_vec()));
        let field = key.iter().fold(format!("{}/", window.field), |field, byte| field + &format!("{byte:02x}"));
        let shared = self.live_series(window.execution, window.stream, &field)?;
        let mut series = lock(&shared)?;
        let resolution = self.storage_settings().previews.histogram_bins.get();
        let empty = |settled| Folded {
            settled,
            through: settled,
            totals: Totals::default(),
            histogram: Histogram::new(resolution),
            bounds: None,
        };
        let folded = series.folded.get_or_insert_with(|| empty(0));
        if window.through < folded.through {
            return Ok(None);
        }
        let Some(settled) = self.settled(&plan, window, folded.settled)? else { return Ok(None) };
        let mut tail = empty(settled);
        let read = self.numeric_batches(NumericWindow { after: folded.settled, ..window }, |batch, column| {
            stream_windows::visit_numbers(batch, column, |position, time, value| {
                (if position <= settled { &mut *folded } else { &mut tail }).push(position, time, value);
                Ok(())
            })
        });
        // A Read Failing Partway Leaves Rows Folded Twice Over, So the Next Read Folds Anew.
        if let Err(error) = read {
            series.folded = None;
            return Err(error);
        }
        (folded.settled, folded.through) = (settled, window.through);
        tail.totals.merge(&folded.totals);
        tail.histogram.merge(&folded.histogram);
        tail.bounds = [tail.bounds, folded.bounds].into_iter().flatten().reduce(|(a, b), (c, d)| (a.min(c), b.max(d)));
        Ok(Some(tail))
    }

    fn live_series(&self, execution: &str, stream: &str, field: &str) -> Result<Shared> {
        let mut live = self.live.lock().map_err(|_| Error::Data("restart after the live series cache failed"))?;
        Ok(live.shared((execution.into(), stream.into(), field.into())))
    }

    /// Seed From the Saved Envelope Once. Each Subsequent Pass Extends Bounds, Totals and All Grids Together
    /// in Storage Position Order, Including New Rows Whose Source Times Precede Earlier Appends.
    fn advance(&self, series: &mut Series, execution: &str, stream: &str, field: &str, through: u64) -> Result<bool> {
        let folded = series.through.unwrap_or_default();
        if series.through.is_some() && through <= folded {
            return Ok(through == folded);
        }
        let window = NumericWindow {
            execution,
            stream,
            field,
            after: folded,
            through,
            start_ns: i64::MIN,
            end_ns: i64::MAX,
            bins: NonZeroUsize::MIN,
        };
        if series.through.is_none()
            && let Some(envelope) = self.envelope(window)?
        {
            series.bounds = previews::bounds(&envelope);
            series.totals = envelope.totals().clone();
        } else {
            let read = self.numeric_batches(window, |batch, column| {
                stream_windows::visit_numbers(batch, column, |position, time, value| {
                    series.bounds = Some(series.bounds.map_or((time, time), |(first, last)| (first.min(time), last.max(time))));
                    series.totals.push(position, value);
                    series.grids.iter_mut().for_each(|grid| grid.push(position, time, value));
                    Ok(())
                })
            });
            // A Cancelled Page May Have Folded Only a Prefix. Never Reuse It on Reconnect.
            if let Err(error) = read {
                *series = Series::default();
                return Err(error);
            }
        }
        series.through = Some(through);
        Ok(true)
    }

    /// The Series' Grid of `width` Cells Holding the Window's Start, Kept Within Twice the Window Before It: Kept,
    /// Merged From a Finer Grid, or Gathered Once From Closed Chunks' Pyramids or, to Total Its Cells, Its Rows.
    fn grid(&self, series: &mut Series, window: NumericWindow<'_>, width: i64, totals: bool) -> Result<usize> {
        series.reads += 1;
        let read = series.reads;
        let floor = window.start_ns.div_euclid(width) * width;
        let span = window.end_ns.saturating_sub(window.start_ns);
        let ceiling = window.end_ns.saturating_add(span);
        let usable = |grid: &Grid| grid.floor <= window.start_ns && grid.ceiling >= window.end_ns && (grid.totals || !totals);
        let index = match series.grids.iter().position(|grid| grid.width == width && usable(grid)) {
            Some(index) => index,
            None => {
                let finer = series.grids.iter().filter(|grid| grid.width < width && usable(grid)).max_by_key(|grid| grid.width);
                let grid = match finer {
                    Some(finer) => finer.coarsen(width, read),
                    None => self.gather(series, window, width, floor, totals, ceiling)?,
                };
                if series.grids.len() >= GRIDS
                    && let Some(oldest) = series.grids.iter().enumerate().min_by_key(|(_, grid)| grid.read).map(|(index, _)| index)
                {
                    series.grids.swap_remove(oldest);
                }
                series.grids.push(grid);
                series.grids.len() - 1
            }
        };
        let grid = &mut series.grids[index];
        grid.read = read;
        // Extend Coverage Only When No Saved Value Could Have Been Skipped Above the Old Ceiling.
        if series.bounds.is_some_and(|(_, last)| last <= grid.ceiling) {
            grid.ceiling = ceiling.max(grid.ceiling);
        }
        // A Sliding Window Keeps Twice Its Span of Cells, So Its Grid Stays as Small as the Window.
        let keep = window.start_ns.saturating_sub(span).div_euclid(width) * width;
        if keep > grid.floor {
            grid.cells = grid.cells.split_off(&keep.div_euclid(width));
            grid.floor = keep;
        }
        Ok(index)
    }

    fn gather(&self, series: &Series, window: NumericWindow<'_>, width: i64, floor: i64, totals: bool, ceiling: i64) -> Result<Grid> {
        let mut grid = Grid {
            width,
            floor,
            ceiling,
            totals,
            cells: BTreeMap::new(),
            read: series.reads,
        };
        let Some((_, last)) = series.bounds else { return Ok(grid) };
        let rows = NumericWindow {
            after: 0,
            through: series.through.unwrap_or_default(),
            start_ns: floor,
            end_ns: last.min(ceiling).max(floor),
            ..window
        };
        if totals {
            self.numeric_batches(rows, |batch, column| {
                stream_windows::visit_numbers(batch, column, |position, time, value| {
                    grid.push(position, time, value);
                    Ok(())
                })
            })?;
        } else {
            grid.cells = self
                .preview_cells(rows, width)?
                .into_iter()
                .map(|(ordinal, bucket)| (ordinal, Cell { bucket, totals: Totals::default() }))
                .collect();
        }
        Ok(grid)
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn lock(shared: &Shared) -> Result<MutexGuard<'_, Series>> {
    shared.lock().map_err(|_| Error::Data("restart after a live series failed"))
}

/* === Tests === */
