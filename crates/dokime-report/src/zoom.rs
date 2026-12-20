// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! The frame owns each sample once. Coarser levels in its report context
//! contain only indices into those same columns, in source order.

use dokime_protocol::model::{Value, value::Kind};
#[cfg(not(target_arch = "wasm32"))]
use dokime_protocol::{
    host::plots::{PlotEnvelope, PlotPayload, PlotRequest},
    model::{AxisScale, PlotKind},
};
use prost::Message;

#[derive(Message)]
pub struct Pyramid {
    #[prost(message, repeated, tag = "1")]
    pub traces: Vec<Trace>,
}

#[derive(Message)]
pub struct Trace {
    #[prost(double, tag = "2")]
    span: f64,
    #[prost(message, repeated, tag = "1")]
    levels: Vec<Level>,
}

#[derive(Message)]
struct Level {
    #[prost(double, tag = "1")]
    width: f64,
    #[prost(uint32, repeated, tag = "2")]
    indices: Vec<u32>,
}

impl Trace {
    /// The coarsest buckets no wider than a pixel. None selects the original frame.
    pub fn select(&self, span: Option<f64>, pixels: f64) -> Option<(usize, &[u32])> {
        let width = span.unwrap_or(self.span) / pixels.max(1.);
        self.levels.iter().enumerate().find(|(_, level)| level.width <= width).map(|(i, level)| (i, level.indices.as_slice()))
    }
}

impl Pyramid {
    pub fn read(context: Option<&Value>) -> Option<Self> {
        let Kind::Data(bytes) = context?.kind.as_ref()? else { return None };
        Self::decode(bytes.as_slice()).ok()
    }
}

/// Per plot, including references in the overviews. Reserve a quarter for
/// the index, which can also use any space left by a short or sparse trace.
pub const POINTS: u64 = 1_000_000;
#[cfg(not(target_arch = "wasm32"))]
const PANEL: usize = 1024;

#[cfg(not(target_arch = "wasm32"))]
pub fn sampled(plot: &PlotRequest) -> bool {
    matches!(plot.plot_type(), PlotKind::TimeSeries | PlotKind::FrequencySeries | PlotKind::Xy | PlotKind::Trajectory)
        && plot.xy_interval.is_none()
}

#[cfg(not(target_arch = "wasm32"))]
pub fn index(requests: &[PlotRequest], envelopes: &mut [PlotEnvelope]) {
    use rayon::prelude::*;
    requests.par_iter().zip_eq(envelopes).for_each(|(request, envelope)| {
        if sampled(request)
            && let Some(data) = &mut envelope.payload
        {
            if request.plot_type() == PlotKind::TimeSeries
                && let Some(frame) = &mut data.frame
                && frame.point_count > 4 * PANEL as u64
            {
                // Numeric x already contains the source time. The live frame
                // signature and duplicate RFC 3339 strings are unnecessary offline.
                frame.signature.clear();
                for column in &mut frame.series {
                    column.instants.clear();
                }
            }
            index_frame(data, request.x_scale() == AxisScale::Log);
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn index_frame(payload: &mut PlotPayload, log_x: bool) {
    use rayon::prelude::*;
    let Some(frame) = &payload.frame else { return };
    let budget = POINTS.saturating_sub(frame.point_count) as usize / frame.series.len().max(1);
    let traces = frame
        .series
        .par_iter()
        .map(|column| {
            if column.y.len() <= 4 * PANEL {
                return Trace::default();
            }
            let values;
            let x = if !frame.time.is_empty() {
                &frame.time
            } else {
                values = column
                    .x
                    .iter()
                    .map(|v| match &v.kind {
                        Some(Kind::Number(n)) => *n,
                        Some(Kind::Integer(n)) => *n as f64,
                        Some(Kind::UnsignedInteger(n)) => *n as f64,
                        Some(Kind::Exact(n)) => {
                            n.numerator.parse::<f64>().unwrap_or(f64::NAN) / n.denominator.parse::<f64>().unwrap_or(f64::NAN)
                                * if n.negative { -1. } else { 1. }
                        }
                        Some(Kind::Datetime(t)) => t.seconds as f64 + f64::from(t.nanos) / 1e9,
                        _ => f64::NAN,
                    })
                    .collect::<Vec<_>>();
                &values
            };
            let y: Vec<_> = column.y.iter().map(|v| v.value.unwrap_or(f64::NAN)).collect();
            if log_x {
                let log: Vec<_> = x.iter().map(|v| v.log10()).collect();
                build(&log, &y, budget)
            } else {
                build(x, &y, budget)
            }
        })
        .collect::<Vec<_>>();
    if traces.iter().any(|t| !t.levels.is_empty()) {
        payload.context = Some(Value {
            kind: Some(Kind::Data(Pyramid { traces }.encode_to_vec())),
        });
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn build(x: &[f64], y: &[f64], mut budget: usize) -> Trace {
    use rayon::prelude::*;
    // First, last and both extrema per column of a typical 1024 px panel.
    let mut sizes = Vec::new();
    let mut buckets = PANEL;
    while 4 * buckets < y.len() && 4 * buckets <= budget {
        sizes.push(buckets);
        budget -= 4 * buckets;
        buckets *= 4;
    }
    if sizes.is_empty() || x.len() != y.len() || !x.iter().chain(y).all(|v| v.is_finite()) {
        return Trace::default();
    }
    let mut order: Vec<_> = (0..x.len()).collect();
    if !x.is_sorted() {
        order.par_sort_by(|&a, &b| x[a].total_cmp(&x[b]));
    }
    let min = x[order[0]];
    let span = x[order[x.len() - 1]] - min;
    let levels = sizes
        .into_par_iter()
        .map(|buckets| {
            let width = span / buckets as f64;
            let mut indices = Vec::with_capacity(4 * buckets);
            let mut start = 0;
            for i in 1..=buckets {
                let end = if i == buckets {
                    x.len()
                } else if width > 0. {
                    start + order[start..].partition_point(|&j| x[j] < min + width * i as f64)
                } else {
                    i * x.len() / buckets
                };
                if start == end {
                    continue;
                }
                let first = order[start];
                let (mut low, mut high) = (first, first);
                for &j in &order[start + 1..end] {
                    if y[j] < y[low] {
                        low = j
                    }
                    if y[j] > y[high] {
                        high = j
                    }
                }
                indices.extend([first as u32, low as u32, high as u32, order[end - 1] as u32]);
                start = end;
            }
            // A trajectory may cross the same x column many times.
            indices.sort_unstable();
            indices.dedup();
            Level { width, indices }
        })
        .collect();
    Trace { span, levels }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dokime_protocol::host::plots::{NullableNumber, PlotColumn, PlotFrame};

    #[test]
    fn zoom_uses_enough_columns_and_reaches_the_stored_values() {
        let mut frame = PlotFrame::default();
        let mut trace = PlotColumn::default();
        for i in 0..131072 {
            frame.time.push(i as f64);
            trace.y.push(NullableNumber {
                value: Some(if i == 65637 { 1e6 } else { i as f64 }),
            });
        }
        frame.series.push(trace);
        let mut payload = PlotPayload {
            frame: Some(frame.clone()),
            ..Default::default()
        };
        index_frame(&mut payload, false);
        let decoded = PlotPayload::decode(payload.encode_to_vec().as_slice()).unwrap();
        let pyramid = Pyramid::read(decoded.context.as_ref()).unwrap();
        let trace = &pyramid.traces[0];
        assert_eq!(trace.levels.len(), 3);
        for level in &trace.levels {
            assert!(level.indices.contains(&65637));
            assert!(level.indices.windows(2).all(|p| p[0] < p[1]));
        }
        let zoomed = trace.select(Some(8192.), 1000.).unwrap().1;
        assert!(zoomed.iter().filter(|&&i| (65536..73728).contains(&i)).count() >= 1000);
        assert!(zoomed.len() > trace.select(None, 1000.).unwrap().1.len());
        assert!(trace.select(Some(10.), 1000.).is_none());
        assert_eq!(decoded.frame.unwrap(), frame);
    }

    #[test]
    fn zoom_and_playback_keep_xy_colours_attached_to_their_samples() {
        use dokime_plots::{ColorBy, Mode, Plot, Viewport, Xy};
        use dokime_protocol::{
            host::plots::{PlotColumn, PlotFrame},
            model::PlotKind,
        };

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
        let mut detail = crate::detail::Detail::new(&mut model, pyramid).unwrap();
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

    #[test]
    fn a_path_retains_source_order_and_extrema_when_x_reverses() {
        let x: Vec<_> = (0..16384).map(|i| f64::from(i % 1000)).collect();
        let mut y = vec![0.; x.len()];
        y[7551] = 99.;
        y[8551] = -99.;
        let trace = build(&x, &y, 4 * PANEL);
        let indices = trace.select(None, 800.).unwrap().1;
        assert!(indices.contains(&7551) && indices.contains(&8551));
        assert!(indices.windows(2).all(|p| p[0] < p[1]));
    }
}
