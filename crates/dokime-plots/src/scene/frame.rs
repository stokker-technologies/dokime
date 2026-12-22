// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;
/// The estimated width of `text` at `size`.
pub(super) fn text_width(text: &str, size: f32) -> f32 {
    text.chars().count() as f32 * size * 0.6
}

/// Maps data values into the plot area.
#[derive(Clone, Copy)]
pub(super) struct Mapping {
    pub(super) area: Rect,
    pub(super) x: Range,
    pub(super) y: Range,
}

impl Mapping {
    pub(super) fn sx(&self, value: f64) -> f32 {
        self.area.x + (self.x.fraction(value) * self.area.w as f64) as f32
    }

    pub(super) fn sy(&self, value: f64) -> f32 {
        self.area.bottom() - (self.y.fraction(value) * self.area.h as f64) as f32
    }

    pub(super) fn point(&self, x: f64, y: f64) -> [f32; 2] {
        [self.sx(x), self.sy(y)]
    }

    pub(super) fn data_x(&self, pixel: f32) -> f64 {
        self.x.at(((pixel - self.area.x) / self.area.w) as f64)
    }

    pub(super) fn data_y(&self, pixel: f32) -> f64 {
        self.y.at(((self.area.bottom() - pixel) / self.area.h) as f64)
    }
}

/// An entry in the legend, with the hovered value beside it.
pub(super) struct Entry {
    pub(super) label: String,
    pub(super) color: Color,
    pub(super) value: Option<String>,
}

/// The title, axis labels and legend.
pub(super) struct Header {
    pub(super) title: String,
    pub(super) entries: Vec<Entry>,
    pub(super) left_label: String,
    pub(super) right_label: String,
}

/// Reserve the title above the axes and the wrapped legend below them.
pub(super) fn layout(
    header: &Header, [width, height]: [f32; 2], left: f32, theme: &Theme, scene: &mut Scene, viewport: &Viewport,
) -> (f32, f32) {
    let over = &mut scene.over;
    let mut y = PAD;
    if !header.title.is_empty() {
        over.push(text([PAD, y], &header.title, TITLE_FONT, theme.foreground, Align::Start, Align::Start));
        y += TITLE_FONT + 7.0;
    }
    let mut footer = PAD;
    scene.readout.entries = header
        .entries
        .iter()
        .map(|e| super::ReadoutEntry {
            label: e.label.clone(),
            color: e.color,
            value: e.value.clone(),
        })
        .collect();
    if viewport.legend && header.entries.len() > 1 {
        let start = over.len();
        let left = PAD + left;
        let (mut x, mut row) = (left, 0);
        for (index, entry) in header.entries.iter().enumerate() {
            let label = match &entry.value {
                Some(value) => format!("{} {value}", entry.label),
                None => entry.label.clone(),
            };
            let width_needed = 14.0 + text_width(&label, FONT);
            if x + width_needed > width - PAD && x > left {
                row += 1;
                x = left;
            }
            let top = row as f32 * (ROW + 4.);
            over.push(Primitive::Rect {
                rect: Rect { x, y: top + 3.0, w: 9.0, h: 9.0 },
                color: if viewport.hidden.contains(index) { theme.muted } else { entry.color },
            });
            let ink = if viewport.hidden.contains(index) { theme.muted } else { theme.foreground };
            over.push(text([x + 13.0, top], &label, FONT, ink, Align::Start, Align::Start));
            scene.legend.push((Rect { x, y: top, w: width_needed, h: ROW }, index));
            x += width_needed + 22.0;
        }
        footer += (row + 1) as f32 * (ROW + 4.) + PAD;
        let offset = height - footer + PAD;
        for (r, _) in &mut scene.legend {
            r.y += offset;
        }
        for item in &mut over[start..] {
            match item {
                Primitive::Rect { rect, .. } => rect.y += offset,
                Primitive::Text(t) => t.at[1] += offset,
                _ => unreachable!(),
            }
        }
    }
    if !(header.left_label.is_empty() && header.right_label.is_empty()) {
        y += 4.0;
        over.push(text([PAD, y], &header.left_label, FONT, theme.muted, Align::Start, Align::Start));
        over.push(text([width - PAD, y], &header.right_label, FONT, theme.muted, Align::End, Align::Start));
        y += ROW;
    }
    (y + 4.0, footer)
}

pub(super) fn text(at: [f32; 2], content: &str, size: f32, color: Color, horizontal: Align, vertical: Align) -> Primitive {
    // An axis title carries its unit after a separator: the unit is drawn fainter, unbracketed.
    let (content, unit) = match content.split_once(UNIT) {
        Some((label, unit)) => (label, Some((unit.to_owned(), color.with_alpha(color.a * 0.6)))),
        None => (content, None),
    };
    Primitive::Text(Text {
        at,
        text: content.to_owned(),
        size,
        color,
        unit,
        horizontal,
        vertical,
    })
}

/// The widest tick label, for a gutter.
pub(super) fn gutter(ticks: &[Tick]) -> f32 {
    ticks.iter().map(|tick| text_width(&tick.label, FONT)).fold(0.0, f32::max)
}

/// Grid lines under the data, as one broken polyline.
pub(super) fn grid_lines(mapping: &Mapping, x_ticks: &[Tick], y_ticks: &[Tick], theme: &Theme) -> Primitive {
    let area = mapping.area;
    let mut points = Vec::with_capacity((x_ticks.len() + y_ticks.len()) * 3);
    for tick in y_ticks {
        let y = mapping.sy(tick.value).round() + 0.5;
        points.extend([[area.x, y], [area.right(), y], [f32::NAN; 2]]);
    }
    for tick in x_ticks {
        let x = mapping.sx(tick.value).round() + 0.5;
        points.extend([[x, area.y], [x, area.bottom()], [f32::NAN; 2]]);
    }
    Primitive::Line { points, color: theme.grid, width: 1.0 }
}

pub(super) fn crosshair(area: Rect, hover: Option<[f32; 2]>, theme: &Theme, over: &mut Vec<Primitive>) {
    let Some([x, y]) = hover.filter(|p| p[0] >= area.x && p[0] <= area.right()) else { return };
    let mut points = vec![[x, area.y], [x, area.bottom()]];
    if area.contains([x, y]) {
        points.extend([[f32::NAN; 2], [area.x, y], [area.right(), y]]);
    }
    over.push(Primitive::Line {
        points,
        color: theme.foreground,
        width: 1.,
    });
}

pub(super) fn x_title(label: &str, axes: &Axes) -> String {
    if axes.time_origin.is_some() { unit("Elapsed Time", "s") } else { unit(label, &axes.x_unit) }
}

pub(super) fn x_labels(ticks: &[Tick], map: &Mapping, theme: &Theme, over: &mut Vec<Primitive>) {
    let mut end = 0.;
    for tick in ticks {
        let width = text_width(&tick.label, FONT) + 4.;
        let x = (map.sx(tick.value) - width / 2.).min(map.area.right() - width).max(0.);
        if x >= end {
            over.push(text([x + width, map.area.bottom() + 4.], &tick.label, FONT, theme.muted, Align::End, Align::Start));
            end = x + width + 4.;
        }
    }
}

/// Tick labels left of, right of, or below the area.
pub(super) fn tick_labels(
    ticks: &[Tick], at: impl Fn(f64) -> [f32; 2], horizontal: Align, vertical: Align, theme: &Theme, over: &mut Vec<Primitive>,
) {
    for tick in ticks {
        over.push(text(at(tick.value), &tick.label, FONT, theme.muted, horizontal, vertical));
    }
}

/// A box of text lines near `anchor`, kept inside `bounds`.
pub(super) fn tooltip(lines: &[String], anchor: [f32; 2], bounds: Rect, theme: &Theme, over: &mut Vec<Primitive>) {
    let width = lines.iter().map(|line| text_width(line, FONT)).fold(0.0, f32::max) + 12.0;
    let height = lines.len() as f32 * ROW + 6.0;
    let mut x = anchor[0] + 14.0;
    if x + width > bounds.right() {
        x = anchor[0] - 14.0 - width;
    }
    x = x.max(bounds.x);
    let y = (anchor[1] - height - 8.0).max(bounds.y);
    over.push(Primitive::Rect {
        rect: Rect { x, y, w: width, h: height },
        color: theme.crosshair,
    });
    over.push(Primitive::Rect {
        rect: Rect {
            x: x + 1.,
            y: y + 1.,
            w: width - 2.,
            h: height - 2.,
        },
        color: theme.background,
    });
    for (index, line) in lines.iter().enumerate() {
        over.push(text([x + 6.0, y + 3.0 + index as f32 * ROW], line, FONT, theme.foreground, Align::Start, Align::Start));
    }
}

/// The steady falling-behind notice in the area's top-right corner.
pub(super) fn lag_notice(lag: Option<u64>, area: Rect, theme: &Theme, over: &mut Vec<Primitive>) {
    let Some(seconds) = lag else { return };
    let label = format!("Falling Behind · {seconds} s");
    let width = text_width(&label, FONT) + 16.0;
    let rect = Rect {
        x: area.right() - width - 6.0,
        y: area.y + 6.0,
        w: width,
        h: ROW + 4.0,
    };
    over.push(Primitive::Rect {
        rect,
        color: theme.warning.with_alpha(0.16),
    });
    over.push(text([rect.x + 8.0, rect.y + 2.0], &label, FONT, theme.warning, Align::Start, Align::Start));
}

/// A colour bar with its ticks right of the area, in the gutter the caller reserved.
pub(super) fn color_bar(shading: Shading, area: Rect, frame_scale: f32, cache: &mut Cache, theme: &Theme, over: &mut Vec<Primitive>) {
    let Shading { range, scale, levels } = shading;
    let rect = Rect {
        x: area.right() + PAD,
        y: area.y,
        w: COLOR_BAR,
        h: area.h,
    };
    let (width, height) = ((COLOR_BAR * frame_scale).ceil() as u32, (area.h * frame_scale).ceil().max(1.0) as u32);
    let key = hash((scale, levels, width, height, "bar"));
    let bar = cache.raster(key, || raster::color_bar(scale, levels, width, height));
    over.push(Primitive::Image { rect, raster: bar });
    let mapping = Mapping { area: rect, x: Range::UNIT, y: range };
    let ticks = ticks::ticks(range, (area.h / 40.0).max(2.0) as usize, AxisKind::Value);
    tick_labels(&ticks, |value| [rect.right() + 4.0, mapping.sy(value)], Align::Start, Align::Center, theme, over);
}

pub(super) fn hash(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

pub(super) fn range_bits(range: Range) -> (u64, u64) {
    (range.min.to_bits(), range.max.to_bits())
}

/// The first and last finite values of an ascending column.
pub(super) fn ends(column: &[f64]) -> Option<Range> {
    let first = column.iter().copied().find(|value| value.is_finite())?;
    let last = column.iter().rev().copied().find(|value| value.is_finite())?;
    Some(Range { min: first, max: last })
}

/// The range of a column, reduced in parallel.
pub(super) fn extent(column: &[f64]) -> Option<Range> {
    column.par_chunks(1 << 16).filter_map(|chunk| Range::of(chunk.iter().copied())).reduce_with(Range::union)
}

pub(super) fn union(a: Option<Range>, b: Option<Range>) -> Option<Range> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.union(b)),
        (a, b) => a.or(b),
    }
}

pub(super) fn trace_color(trace: &Trace, index: usize, theme: &Theme) -> Color {
    trace.color.unwrap_or_else(|| theme.trace(index))
}

/// The area left after the header, the left gutter, the right gutter and the x axis.
pub(super) fn area(size: [f32; 2], top: f32, left: f32, right: f32, bottom: f32) -> Rect {
    let x = PAD + left;
    Rect {
        x,
        y: top,
        w: (size[0] - x - right - PAD).max(1.0),
        h: (size[1] - top - bottom).max(1.0),
    }
}

pub(super) fn project(v: f64, log: bool) -> f64 {
    if !log {
        v
    } else if v > 0. {
        v.log10()
    } else {
        f64::NAN
    }
}
pub(super) fn vertical_kind(axes: &Axes) -> AxisKind {
    if axes.count_y && !axes.log_y { AxisKind::Count } else { kind(axes.log_y) }
}

pub(super) fn kind(log: bool) -> AxisKind {
    if log { AxisKind::Log } else { AxisKind::Value }
}
/// Separates an axis title from its unit until `text` draws them.
pub(super) const UNIT: char = '\u{1f}';

pub(super) fn unit(label: &str, unit: &str) -> String {
    if unit.is_empty() { label.into() } else { format!("{}{UNIT}{unit}", label.trim()) }
}

impl Primitive {
    // Encode dash breaks once so every renderer draws the same path.
    fn dashed([x, y]: [f32; 2], length: f32, vertical: bool, color: Color) -> Self {
        let point = |d| if vertical { [x, y + d] } else { [x + d, y] };
        let mut points = Vec::with_capacity((length / 9.).ceil() as usize * 3);
        let mut at = 0.;
        while at < length {
            points.extend([point(at), point((at + 5.).min(length)), [f32::NAN; 2]]);
            at += 9.;
        }
        Self::Line { points, color, width: 2. }
    }
}

/// The row marker labels take above the plot area, clear of the axis titles over it.
pub(super) fn marker_height(axes: &Axes) -> f32 {
    if axes.markers.is_empty() { 0. } else { ROW + 6. }
}

pub(super) fn guides(scene: &mut Scene, map: Mapping, axes: &Axes, hover: Option<[f32; 2]>, theme: &Theme) {
    let a = map.area;
    let top = if axes.markers.is_empty() { a.y } else { a.y - ROW };
    let mut limits = vec![];
    for band in &axes.bands {
        let y = map.sy(project(band.max, axes.log_y));
        let bottom = map.sy(project(band.min, axes.log_y));
        if y.is_finite() && bottom > y {
            scene.data.push(Primitive::Rect {
                rect: Rect { x: a.x, y, w: a.w, h: bottom - y },
                color: band.color.with_alpha(0.16),
            });
        }
        limits.push((y, &band.label, band.color));
    }
    for line in &axes.lines {
        let y = map.sy(project(line.value, axes.log_y));
        if y >= a.y && y <= a.bottom() {
            scene.data.push(Primitive::dashed([a.x, y], a.w, false, line.color));
            limits.push((y, &line.label, line.color));
        }
    }
    let mut end = a.x;
    let mut hits = vec![];
    let hover = hover.filter(|p| (a.x..=a.right()).contains(&p[0]) && (top..=a.bottom()).contains(&p[1]));
    for marker in &axes.markers {
        let x = map.sx(project(marker.x, axes.log_x));
        if !(a.x..=a.right()).contains(&x) {
            continue;
        }
        // Start below an earlier label when markers are close together.
        let start = if x < end { a.y - 2. } else { top };
        scene.over.push(Primitive::dashed([x, start], a.y - start, true, marker.color));
        scene.data.push(Primitive::dashed([x, a.y], a.h, true, marker.color));
        let first = marker.label.lines().next().unwrap_or_default();
        let short;
        let label = if first.chars().count() > 32 {
            short = format!("{}…", first.chars().take(31).collect::<String>());
            &short
        } else {
            first
        };
        let width = text_width(label, FONT);
        let left = if x + 5. + width <= a.right() { x + 5. } else { x - 5. - width };
        let mut hit = hover.is_some_and(|p| (p[0] - x).abs() <= 5.);
        if left >= end {
            let rect = Rect { x: left, y: top, w: width, h: ROW };
            hit |= hover.is_some_and(|p| rect.contains(p));
            end = rect.right() + PAD;
            scene.over.push(text([left, top + 1.], label, FONT, marker.color, Align::Start, Align::Start));
        }
        if hit {
            for line in marker.label.lines() {
                let chars: Vec<_> = line.chars().collect();
                hits.extend(chars.chunks((a.w / (FONT * 0.6) - 3.).max(1.) as usize).map(|chunk| chunk.iter().collect::<String>()));
            }
        }
    }
    limit_labels(&limits, a, theme, &mut scene.data);
    if let Some(p) = hover
        && !hits.is_empty()
    {
        tooltip(&hits, p, a, theme, &mut scene.over);
    }
}

/// Labels limits inside the plot area, away from the axis titles: above the limit, or under it
/// where the label would leave the area, or at the edge nearest to a limit out of view. Each takes
/// the closest free row, on a backing that keeps it readable over traces, bands and lines.
fn limit_labels(limits: &[(f32, &String, Color)], area: Rect, theme: &Theme, data: &mut Vec<Primitive>) {
    let (first, last) = (area.y + 2., (area.bottom() - ROW).max(area.y + 2.));
    let mut taken: Vec<f32> = vec![];
    for &(y, label, color) in limits.iter().filter(|(y, label, _)| y.is_finite() && !label.is_empty()) {
        let wanted = if y - ROW < area.y { y + 2. } else { y - ROW }.clamp(first, last);
        let row = taken
            .iter()
            .flat_map(|other| [other - ROW - 0.5, other + ROW + 0.5])
            .chain([wanted])
            .filter(|row| (first..=last).contains(row) && taken.iter().all(|other| (other - row).abs() >= ROW))
            .min_by(|a, b| (a - wanted).abs().total_cmp(&(b - wanted).abs()))
            .unwrap_or(wanted);
        taken.push(row);
        data.push(Primitive::Rect {
            rect: Rect {
                x: area.x + 1.,
                y: row,
                w: text_width(label, FONT) + 6.,
                h: ROW - 1.,
            },
            color: theme.background.with_alpha(0.85),
        });
        data.push(text([area.x + 4., row], label, FONT, color, Align::Start, Align::Start));
    }
}

pub(super) fn entries<'a>(labels: impl Iterator<Item = &'a String>, theme: &Theme) -> Vec<Entry> {
    labels
        .enumerate()
        .map(|(i, label)| Entry {
            label: label.clone(),
            color: theme.trace(i),
            value: None,
        })
        .collect()
}

pub(super) fn cartesian(
    frame: &Frame, header: Header, axes: &Axes, x_label: &str, categories: &[String], x: Range, y: Range,
) -> (Scene, Mapping) {
    let mut scene = Scene::default();
    let theme = frame.theme;
    let yt = ticks::ticks(
        y,
        (frame.size[1] / 50.) as usize,
        if matches!(frame.plot, Plot::Histogram(_)) && !axes.log_y { AxisKind::Count } else { vertical_kind(axes) },
    );
    let (top, footer) = layout(&header, frame.size, gutter(&yt) + 6., theme, &mut scene, frame.viewport);
    let bottom = if x_label.is_empty() && axes.x_unit.is_empty() { ROW + 4. } else { ROW * 2. + 4. };
    let right = if header.right_label.is_empty() { PAD } else { text_width("100", FONT) + 6. };
    let a = area(frame.size, top + marker_height(axes), gutter(&yt) + 6., right, bottom + footer);
    scene.area = a;
    let map = Mapping { area: a, x, y };
    let xt = if categories.is_empty() {
        ticks::ticks(x, (a.w / 90.).max(2.) as usize, kind(axes.log_x))
    } else {
        let stride = (categories.len() as f32 * 70. / a.w).ceil().max(1.) as usize;
        categories
            .iter()
            .enumerate()
            .step_by(stride)
            .map(|(i, label)| Tick {
                value: i as f64 + 0.5,
                label: label.clone(),
            })
            .collect()
    };
    scene.under.push(grid_lines(&map, &xt, &yt, theme));
    tick_labels(&yt, |v| [a.x - 6., map.sy(v)], Align::End, Align::Center, theme, &mut scene.over);
    x_labels(&xt, &map, theme, &mut scene.over);
    scene.over.push(text(
        [a.x + a.w / 2., a.bottom() + ROW + 4.],
        &unit(x_label, &axes.x_unit),
        FONT,
        theme.muted,
        Align::Center,
        Align::Start,
    ));
    (scene, map)
}
pub(super) fn cell(scene: &mut Scene, frame: &Frame, rect: Rect, color: Color, label: impl FnOnce() -> String) {
    scene.data.push(Primitive::Rect { rect, color });
    if let Some(p) = frame.hover.filter(|p| scene.area.contains(*p) && rect.contains(*p)) {
        tooltip(&[label()], p, scene.area, frame.theme, &mut scene.over);
    }
}
