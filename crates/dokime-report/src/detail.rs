// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::zoom::Pyramid;
use dokime_plots::{Plot, Trace, Viewport};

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
        let span = view.holds_x().then(|| view.x.span());
        for (i, (row, levels)) in rows.iter_mut().zip(&self.pyramid.traces).enumerate() {
            let source = &self.source[i];
            let indices = if playing { None } else { levels.select(span, pixels) };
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
