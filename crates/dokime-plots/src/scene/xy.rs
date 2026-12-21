// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;
// === XY and Trajectory === //

/// A trace's colour-by values and the range they span.
struct Coloring<'a> {
    values: &'a [f64],
    range: Range,
    table: Vec<[u8; 4]>,
}

impl Coloring<'_> {
    /// Where the point's value sits on the scale, from 0 to 1.
    fn fraction(&self, index: usize) -> Option<f64> {
        let value = *self.values.get(index)?;
        value.is_finite().then(|| if self.range.span() > 0.0 { self.range.fraction(value).clamp(0.0, 1.0) } else { 0.5 })
    }

    fn rgba(&self, index: usize) -> Option<[u8; 4]> {
        Some(self.table[(self.fraction(index)? * 255.0).round() as usize])
    }
}

pub(super) fn xy(plot: &Xy, frame: Frame<'_>) -> Scene {
    let mut projected = plot.clone();
    for (i, t) in projected.y.iter_mut().enumerate() {
        if frame.viewport.hidden.contains(i) {
            t.x = Column::default();
            t.y = Column::default();
            t.color_by = None;
            continue;
        }
        t.x = frame.cache.project(&t.x, plot.axes.log_x);
        t.y = frame.cache.project(&t.y, plot.axes.log_y);
        if let Some(by) = &t.color_by {
            frame.cache.project(&by.values, false);
        }
    }
    let plot = &projected;
    let x_kind = kind(plot.axes.log_x);
    let y_kind = vertical_kind(&plot.axes);

    let Frame {
        viewport,
        size,
        scale,
        theme,
        hover,
        lag,
        cache,
        ..
    } = frame;
    let mut scene = Scene::default();
    let x_extent = plot.y.iter().filter_map(|t| cache.extent(&t.x)).reduce(Range::union);
    let y_extent = plot.y.iter().filter_map(|t| cache.extent(&t.y)).reduce(Range::union);
    // A window onto the end trails playback at its full span, ending at the last point shown.
    let shown = match (plot.shown_until, viewport.span_x(), x_extent) {
        (Some(n), Some(span), Some(all)) if !viewport.holds_x() => {
            let last = plot.y.iter().filter_map(|t| ends(&t.x[..n.min(t.x.len())])).map(|r| r.max).fold(all.min + span, f64::max);
            Some(Range { max: last.min(all.max), ..all })
        }
        _ => x_extent,
    };
    viewport.track_x(shown);
    // Fit to visible points while keeping the full extent for raster reuse across pans.
    let visible_y = if viewport.span_x().is_some() && !viewport.holds_y() {
        let x = viewport.x;
        plot.y
            .iter()
            .filter_map(|t| {
                let key = hash((t.x.as_ptr(), t.y.as_ptr(), x.min.to_bits(), x.max.to_bits()));
                cache.cached_extent(key, || {
                    t.x.par_chunks(1 << 16)
                        .zip(t.y.par_chunks(1 << 16))
                        .filter_map(|(xs, ys)| Range::of(xs.iter().zip(ys).filter_map(|(&v, &y)| (v >= x.min && v <= x.max).then_some(y))))
                        .reduce_with(Range::union)
                })
            })
            .reduce(Range::union)
    } else {
        y_extent
    };
    viewport.fit(x_extent.map(|range| range.padded(0.03)), visible_y.map(|range| range.padded(0.05)));
    let color_range =
        plot.y.iter().filter_map(|t| t.color_by.as_ref()).map(|by| cache.extent(&by.values)).fold(None, union).unwrap_or(Range::UNIT);
    let colorings: Vec<Option<Coloring>> = plot
        .y
        .iter()
        .map(|trace| {
            trace.color_by.as_ref().map(|by| Coloring {
                values: &by.values,
                range: color_range,
                table: by.scale.table(256),
            })
        })
        .collect();
    // One colour bar serves the plot: the first trace's colour-by.
    let bar = plot.y.iter().zip(&colorings).find_map(|(trace, coloring)| Some((trace.color_by.as_ref()?, coloring.as_ref()?.range)));
    let entries = plot
        .y
        .iter()
        .enumerate()
        .map(|(index, trace)| Entry {
            label: trace.label.clone(),
            color: trace_color(trace, index, theme),
            value: None,
        })
        .collect();
    let right_label = bar.map(|(by, _)| by.label.clone()).unwrap_or_default();
    let estimate = area(size, 60., 48., 0., ROW * 2. + 4.);
    let y_ticks = ticks::ticks(viewport.y, (estimate.h / 40.).max(2.) as usize, y_kind);
    let (top, footer) = layout(
        &Header {
            title: plot.title.clone(),
            entries,
            left_label: unit(&plot.axes.y_label, &plot.axes.y_unit),
            right_label,
        },
        size,
        gutter(&y_ticks) + 6.,
        theme,
        &mut scene,
        viewport,
    );
    let mut over = std::mem::take(&mut scene.over);
    let bar_gutter = bar.map_or(0.0, |(_, range)| {
        let bar_ticks = ticks::ticks(range, (estimate.h / 40.0).max(2.0) as usize, AxisKind::Value);
        PAD + COLOR_BAR + 4.0 + gutter(&bar_ticks)
    });
    let area = area(size, top + marker_height(&plot.axes), gutter(&y_ticks) + 6.0, bar_gutter, ROW * 2.0 + 4.0 + footer);
    let mapping = Mapping { area, x: viewport.x, y: viewport.y };
    let x_ticks = ticks::x_ticks(viewport.x, (area.w / 90.0).max(2.0) as usize, x_kind, plot.axes.time_origin);
    let under = vec![grid_lines(&mapping, &x_ticks, &y_ticks, theme)];

    let columns: Vec<_> = plot
        .y
        .iter()
        .enumerate()
        .map(|(i, t)| {
            (t.x.as_ptr(), t.y.as_ptr(), trace_color(t, i, theme).to_rgba8(), t.color_by.as_ref().map(|b| (b.values.as_ptr(), b.scale)))
        })
        .collect();
    let key = hash((&columns, plot.style as u8, scale.to_bits()));
    // Only the top trace can grow without repainting the traces above it.
    let stream = match (&plot.y[..], plot.style, plot.append_id) {
        ([trace], XyStyle::Trajectory, Some(id)) if trace.color_by.as_ref().is_none_or(|by| by.values.len() >= trace.x.len()) => {
            Some(hash((
                id,
                plot.axes.log_x,
                plot.axes.log_y,
                columns[0].2,
                bar.map(|(by, range)| (by.scale, range_bits(range))),
                scale.to_bits(),
            )))
        }
        _ => None,
    };
    let limit = plot.shown_until.unwrap_or(usize::MAX);
    let count = plot.y.iter().map(|t| t.x.len().min(t.y.len()).min(limit)).max().unwrap_or(0);
    // Keep the whole data extent when it fits, otherwise overscan the zoomed window.
    let cover = |view: Range, extent: Option<Range>| {
        extent.filter(|r| r.span() > 0. && r.span() <= view.span()).map(|r| r.padded(0.01)).unwrap_or_else(|| view.padded(0.15))
    };
    let bounds = Mapping {
        area,
        x: cover(mapping.x, x_extent),
        y: cover(mapping.y, y_extent),
    };
    let device = Mapping {
        area: Rect {
            x: 0.,
            y: 0.,
            w: (area.w as f64 * bounds.x.span() / mapping.x.span()) as f32 * scale,
            h: (area.h as f64 * bounds.y.span() / mapping.y.span()) as f32 * scale,
        },
        ..bounds
    };
    let mut cloud = cache
        .cloud
        .take()
        .filter(|c| {
            let same = c.key == key;
            let grows = plot.style == XyStyle::Trajectory
                && plot.y.len() == 1
                && c.count < count
                && (same || stream.is_some() && stream == c.stream);
            ((same && c.count == count) || grows) && c.covers(device, mapping)
        })
        .unwrap_or_else(|| Cloud::new(device, key, stream));
    if cloud.count < count {
        cloud.draw(plot, &colorings, scale, theme);
        cloud.count = count;
        cloud.key = key;
    }
    let rect = Rect {
        x: mapping.sx(cloud.x.min),
        y: mapping.sy(cloud.y.max),
        w: mapping.sx(cloud.x.max) - mapping.sx(cloud.x.min),
        h: mapping.sy(cloud.y.min) - mapping.sy(cloud.y.max),
    };
    let data = vec![Primitive::Image { rect, raster: cloud.image.clone() }];
    tick_labels(&y_ticks, |value| [area.x - 6.0, mapping.sy(value)], Align::End, Align::Center, theme, &mut over);
    x_labels(&x_ticks, &mapping, theme, &mut over);
    crosshair(area, hover, theme, &mut over);
    over.push(text(
        [area.x + area.w / 2.0, area.bottom() + ROW + 4.0],
        &x_title(&plot.axes.x_label, &plot.axes),
        FONT,
        theme.muted,
        Align::Center,
        Align::Start,
    ));
    if let Some((by, range)) = bar {
        color_bar(Shading { range, scale: by.scale, levels: 0 }, area, scale, cache, theme, &mut over);
    }
    if let Some(cursor) = hover.filter(|point| area.contains(*point)) {
        let hit = cloud.hit(cursor, rect);
        if let Some((_, trace_index, index)) = hit {
            let trace = &plot.y[trace_index];
            let (x, y) = (trace.x[index], trace.y[index]);
            let center = mapping.point(x, y);
            over.push(Primitive::Dot {
                center,
                radius: 4.0,
                color: trace_color(trace, trace_index, theme),
            });
            scene.readout.x = Some(ticks::cursor(x, viewport.x.span(), x_kind, plot.axes.time_origin, &x_ticks, cache.local_time));
            let mut lines = vec![
                trace.label.clone(),
                format!(
                    "{} {}",
                    plot.axes.x_label,
                    ticks::cursor(x, viewport.x.span(), x_kind, plot.axes.time_origin, &x_ticks, cache.local_time)
                ),
                format!("{} {}", plot.axes.y_label, ticks::precision(y, viewport.y.span(), y_kind, &y_ticks)),
            ];
            if let (Some(by), Some(coloring)) = (&trace.color_by, &colorings[trace_index]) {
                lines.push(format!(
                    "{} {}",
                    by.label,
                    ticks::readout(by.values.get(index).copied().unwrap_or(f64::NAN), coloring.range.span(), AxisKind::Value)
                ));
            }
            tooltip(&lines, center, area, theme, &mut over);
        }
    }
    cache.cloud = Some(cloud);
    lag_notice(lag, area, theme, &mut over);
    scene.area = area;
    scene.under = under;
    scene.data = data;
    scene.over = over;
    guides(&mut scene, mapping, &plot.axes, hover, theme);
    scene
}

#[derive(Debug)]
pub(super) struct Cloud {
    key: u64,
    stream: Option<u64>,
    count: usize,
    x: Range,
    y: Range,
    image: Arc<Raster>,
    // One sample per two-by-two device pixels, packed as trace and one-based row.
    hits: Vec<u64>,
}
impl Cloud {
    fn covers(&self, device: Mapping, view: Mapping) -> bool {
        let fits = |cached: Range, wanted: Range, visible: Range, pixels: u32, size: f32| {
            (cached == wanted || (cached.min <= visible.min && cached.max >= visible.max))
                && (cached.span() / wanted.span() * f64::from(size) - pixels as f64).abs() < 1.01
        };
        fits(self.x, device.x, view.x, self.image.width, device.area.w) && fits(self.y, device.y, view.y, self.image.height, device.area.h)
    }

    fn new(m: Mapping, key: u64, stream: Option<u64>) -> Self {
        let width = m.area.w.ceil().max(1.) as u32;
        let height = m.area.h.ceil().max(1.) as u32;
        Self {
            key,
            stream,
            count: 0,
            x: m.x,
            y: m.y,
            image: Arc::new(Raster {
                width,
                height,
                rgba: vec![0; width as usize * height as usize * 4],
            }),
            hits: vec![0; width.div_ceil(2) as usize * height.div_ceil(2) as usize],
        }
    }

    fn draw(&mut self, plot: &Xy, colors: &[Option<Coloring>], scale: f32, theme: &Theme) {
        let (x, y, width, height) = (self.x, self.y, self.image.width, self.image.height);
        let points = plot.style == XyStyle::Points;
        const CHUNK: usize = 1 << 14;
        let chunks: Vec<_> = plot
            .y
            .iter()
            .enumerate()
            .flat_map(|(i, t)| {
                let n = t.x.len().min(t.y.len()).min(plot.shown_until.unwrap_or(usize::MAX));
                (self.count..n).step_by(CHUNK).map(move |start| (i, t, start, (start + CHUNK).min(n)))
            })
            .collect();
        let batches: Vec<_> = chunks
            .into_par_iter()
            .map(|(i, t, start, end)| {
                let mut segments = raster::Strokes::new(height, scale);
                let mut dots = Vec::new();
                let mut samples = Vec::with_capacity(end - start);
                let fixed = trace_color(t, i, theme).to_rgba8();
                let mut last: Option<[f32; 2]> = None;
                // Share one endpoint across chunks to keep the path continuous.
                for j in start.saturating_sub(1)..end {
                    let p = [(x.fraction(t.x[j]) * width as f64) as f32, ((1. - y.fraction(t.y[j])) * height as f64) as f32];
                    let rgba = colors[i].as_ref().map_or(Some(fixed), |c| c.rgba(j));
                    let Some(rgba) = rgba.filter(|_| p[0].is_finite() && p[1].is_finite()) else {
                        last = None;
                        continue;
                    };
                    if j >= start && p[0] >= 0. && p[1] >= 0. && p[0] < width as f32 && p[1] < height as f32 {
                        let cell = p[1] as usize / 2 * width.div_ceil(2) as usize + p[0] as usize / 2;
                        samples.push((cell as u32, j as u32));
                        if points {
                            dots.push(Dot { x: p[0], y: p[1], rgba });
                        }
                        if plot.style == XyStyle::LinePoints {
                            segments.push(raster::Segment {
                                a: [p[0] - DOT_RADIUS * scale, p[1]],
                                b: [p[0] + DOT_RADIUS * scale, p[1]],
                                rgba,
                            });
                        }
                    }
                    if !points {
                        if let Some(mut q) = last {
                            if plot.style == XyStyle::Trajectory
                                && (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) < (PATH_SPACING * scale).powi(2)
                                && j + 1 < end
                            {
                                continue;
                            }
                            if plot.style == XyStyle::Step {
                                let mid = [p[0], q[1]];
                                segments.push(raster::Segment { a: q, b: mid, rgba });
                                q = mid;
                            }
                            segments.push(raster::Segment { a: q, b: p, rgba });
                        }
                        last = Some(p);
                    }
                }
                (i, samples, dots, segments)
            })
            .collect();
        rayon::join(
            || {
                for (i, samples, _, _) in &batches {
                    for &(cell, j) in samples {
                        self.hits[cell as usize] = ((*i as u64) << 32) | (j as u64 + 1);
                    }
                }
            },
            || {
                if points {
                    let dots: Vec<_> = batches.iter().flat_map(|b| b.2.iter().copied()).collect();
                    self.image = Arc::new(raster::dots(&dots, DOT_RADIUS * scale, width, height));
                } else {
                    let chunks: Vec<_> = batches.iter().map(|b| &b.3).collect();
                    Arc::make_mut(&mut self.image).strokes(&chunks, scale);
                }
            },
        );
    }

    fn hit(&self, p: [f32; 2], rect: Rect) -> Option<(f32, usize, usize)> {
        let scale = self.image.width as f32 / rect.w / 2.;
        let x = (p[0] - rect.x) * scale;
        let y = (p[1] - rect.y) * self.image.height as f32 / rect.h / 2.;
        let r = HOVER_REACH * scale;
        let mut best = None;
        let mut distance = r * r;
        for row in (y - r) as usize..=((y + r) as usize).min(self.image.height.div_ceil(2) as usize - 1) {
            for col in (x - r) as usize..=((x + r) as usize).min(self.image.width.div_ceil(2) as usize - 1) {
                let hit = self.hits[row * self.image.width.div_ceil(2) as usize + col];
                if hit == 0 {
                    continue;
                }
                let d = (row as f32 + 0.5 - y).powi(2) + (col as f32 + 0.5 - x).powi(2);
                if d < distance {
                    distance = d;
                    best = Some((d, (hit >> 32) as usize, hit as u32 as usize - 1));
                }
            }
        }
        best
    }
}
