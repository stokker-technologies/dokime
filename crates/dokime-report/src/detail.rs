// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use dokime_plots::{Plot, Trace, Viewport};
use dokime_protocol::zoom::Pyramid;

// Keep the source columns shared. A pan within one level reuses the
// projected columns and the scene cache, as does a cursor move.
pub struct Detail {
    pyramid: Pyramid,
    source: Vec<Trace>,
    selected: Vec<Option<usize>>,
}

fn traces(plot: &mut Plot) -> Option<&mut Vec<Trace>> {
    match plot {
        Plot::TimeSeries(p) => Some(&mut p.y),
        Plot::FrequencySeries(p) => Some(&mut p.y),
        Plot::Xy(p) => Some(&mut p.y),
        _ => None,
    }
}

impl Detail {
    pub fn new(model: &mut Plot, pyramid: Pyramid) -> Option<Self> {
        let source = traces(model)?.clone();
        Some(Self {
            pyramid,
            selected: vec![None; source.len()],
            source,
        })
    }

    pub fn update(&mut self, model: &mut Plot, view: &Viewport, pixels: f64, playing: bool) {
        let Some(rows) = traces(model) else { return };
        for (i, (row, levels)) in rows.iter_mut().zip(&self.pyramid.traces).enumerate() {
            let source = &self.source[i];
            let indices = if playing {
                None
            } else {
                levels.select(view.span_x().map(|span| if view.holds_x() { span } else { span.min(levels.span()) }), pixels)
            };
            let key = indices.map(|(i, _)| i);
            if key == self.selected[i] {
                continue;
            }
            self.selected[i] = key;
            let Some((_, indices)) = indices else {
                *row = source.clone();
                continue;
            };
            if indices.iter().any(|&i| i as usize >= source.x.len()) {
                *row = source.clone();
                continue;
            }
            let pick = |values: &[f64]| indices.iter().map(|&i| values[i as usize]).collect();
            row.x = pick(&source.x);
            row.y = pick(&source.y);
            if let (Some(by), Some(colors)) = (&mut row.color_by, &source.color_by) {
                by.values = pick(&colors.values);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_window_reads_finer_levels_than_the_whole_run() {
        use dokime_plots::{Mode, Plot, TimeSeries, Trace, Viewport};
        use dokime_protocol::host::plots::{NullableNumber, PlotColumn, PlotEnvelope, PlotFrame, PlotPayload, PlotRequest};
        use dokime_protocol::model::PlotKind;
        use dokime_protocol::zoom::index;

        let time: Vec<_> = (0..131072).map(f64::from).collect();
        let column = PlotColumn {
            y: time.iter().map(|&y| NullableNumber { value: Some(y) }).collect(),
            ..Default::default()
        };
        let frame = PlotFrame {
            time: time.clone(),
            series: vec![column],
            point_count: 131072,
            ..Default::default()
        };
        let mut envelope = PlotEnvelope {
            payload: Some(PlotPayload { frame: Some(frame), ..Default::default() }),
            ..Default::default()
        };
        let request = PlotRequest {
            plot_type: PlotKind::TimeSeries as i32,
            ..Default::default()
        };
        index(&[request], std::slice::from_mut(&mut envelope));
        let pyramid = Pyramid::read(envelope.payload.as_ref().unwrap().context.as_ref()).unwrap();
        let mut model = Plot::TimeSeries(TimeSeries {
            y: vec![Trace {
                x: time.clone().into(),
                y: time.into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let mut detail = Detail::new(&mut model, pyramid).unwrap();
        let mut points = |span: Option<f64>| {
            let mode = span.map_or(Mode::Fit, |span| Mode::Last { span });
            detail.update(&mut model, &Viewport::new(mode), 800., false);
            let Plot::TimeSeries(plot) = &model else { unreachable!() };
            plot.y[0].x.len()
        };
        let whole = points(None);
        assert!(points(Some(8192.)) > whole);
        assert_eq!(points(Some(10.)), 131072);
        // A window longer than the run is the whole run.
        assert_eq!(points(Some(1e9)), whole);
    }

    #[test]
    fn zoom_and_playback_keep_xy_colours_attached_to_their_samples() {
        use dokime_plots::{ColorBy, Mode, Plot, Viewport, Xy};
        use dokime_protocol::host::plots::{NullableNumber, PlotColumn, PlotEnvelope, PlotFrame, PlotPayload, PlotRequest};
        use dokime_protocol::model::{PlotKind, Value, value::Kind};
        use dokime_protocol::zoom::index;

        let source = dokime_plots::Trace {
            x: (0..8192).map(f64::from).collect(),
            y: (0..8192).map(|i| if i == 137 { 1e6 } else { f64::from(i) }).collect(),
            color_by: Some(ColorBy {
                label: String::new(),
                values: (0..8192).map(|i| -f64::from(i)).collect(),
                scale: Default::default(),
            }),
            ..Default::default()
        };
        let column = PlotColumn {
            x: source.x.iter().map(|&x| Value { kind: Some(Kind::Number(x)) }).collect(),
            y: source.y.iter().map(|&y| NullableNumber { value: Some(y) }).collect(),
            ..Default::default()
        };
        let mut envelope = PlotEnvelope {
            payload: Some(PlotPayload {
                frame: Some(PlotFrame {
                    series: vec![column],
                    point_count: 8192,
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        let request = PlotRequest {
            plot_type: PlotKind::Trajectory as i32,
            ..Default::default()
        };
        index(&[request], std::slice::from_mut(&mut envelope));
        let pyramid = Pyramid::read(envelope.payload.as_ref().unwrap().context.as_ref()).unwrap();
        let mut model = Plot::Xy(Xy {
            y: vec![source.clone()],
            ..Default::default()
        });
        let mut detail = Detail::new(&mut model, pyramid).unwrap();
        for (mode, playing, full) in
            [(Mode::Fit, false, false), (Mode::Held, false, true), (Mode::Fit, false, false), (Mode::Fit, true, true)]
        {
            detail.update(&mut model, &Viewport::new(mode), 800., playing);
            let Plot::Xy(plot) = &model else { unreachable!() };
            let trace = &plot.y[0];
            assert_eq!(trace == &source, full);
            assert!(trace.y.contains(&1e6));
            assert!(trace.x.iter().zip(trace.color_by.as_ref().unwrap().values.iter()).all(|(x, color)| *x == -*color));
        }
    }
}
