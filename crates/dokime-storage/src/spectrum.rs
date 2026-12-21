// SPDX-License-Identifier: Apache-2.0

use crate::{Error, Result};
use dokime_protocol::host::plots::{NullableNumber, PlotColumn};
use dokime_protocol::model::{FftDetrend, FftWindow, FrequencyLevelUnit, PlotFftOptions, Value, value};
use rayon::prelude::*;
use std::f64::consts::{SQRT_2, TAU};

#[derive(Debug, Default, PartialEq)]
pub struct Spectrum {
    pub frequency: Option<f64>,
    pub magnitude: Option<f64>,
    pub thd: Option<f64>,
    pub harmonics: [Option<f64>; 4],
    pub spur: Option<f64>,
    pub sfdr: Option<f64>,
    pub rms: Option<f64>,
    pub dc: Option<f64>,
}

/// One unaveraged, one-sided peak-amplitude DFT. The display keeps its selected
/// window and detrend. For line measurements always taper with a symmetric Hann
/// (rectangular sidelobes can bury the harmonics), removing DC *before* tapering.
/// Both projections share the same sin/cos pairs, before level conversion or thinning.
pub(crate) fn transform(rows: &[(i64, f64)], options: &PlotFftOptions, bins: usize) -> Result<(PlotColumn, u64, Spectrum)> {
    let count = rows.len();
    if count < 2 {
        return Ok((PlotColumn::default(), count as u64, Spectrum::default()));
    }
    let rate = options.sample_rate_hz.unwrap_or_else(|| 1e9 / (rows[1].0 as i128 - rows[0].0 as i128) as f64);
    if !rate.is_finite() || rate <= 0.0 {
        return Err(Error::Invalid("Read Frequency Plot: Supply a Positive Sample Rate and Distinct Sample Times".into()));
    }
    let n = count as f64;
    let step = rate / n;
    let rectangular = options.window == FftWindow::Rectangular as i32;
    let mean = if options.detrend == FftDetrend::None as i32 { 0.0 } else { rows.iter().map(|r| r.1).sum::<f64>() / n };
    let hann = |i: usize| 0.5 * (1.0 - (TAU * i as f64 / (n - 1.0)).cos());
    let gain = (n - 1.0) * 0.5;
    let display_gain = if rectangular { n } else { gain };
    if count == 2 && !rectangular {
        return Err(Error::Invalid("Read Frequency Plot: Select a Rectangular Window or Include More Samples".into()));
    }
    let dc = rows[0].1 + rows.iter().enumerate().map(|(i, r)| (r.1 - rows[0].1) * hann(i)).sum::<f64>() / gain;
    let mut energy = 0.0;
    let mut squared = 0.0;
    let weighted = rows
        .iter()
        .enumerate()
        .map(|(i, &(_, v))| {
            let h = hann(i);
            let w = if rectangular { 1.0 } else { h };
            energy += (v * w).powi(2);
            squared += w * w;
            ((v - mean) * w, (v - dc) * h)
        })
        .collect::<Vec<_>>();
    let inside = |i: usize| {
        let hz = i as f64 * step;
        options.min_frequency_hz.is_none_or(|min| hz >= min) && options.max_frequency_hz.is_none_or(|max| hz <= max)
    };
    // Keep guard bins for the main lobes of peaks near a displayed band edge.
    let first = (0..=count / 2).find(|&i| inside(i)).unwrap_or(count);
    let last = (0..=count / 2).rfind(|&i| inside(i)).unwrap_or(0);
    let scale = |i: usize| if i == 0 || 2 * i == count { 1.0 } else { 2.0 };
    let spectrum: Vec<_> = (0..=count / 2)
        .into_par_iter()
        .map(|k| {
            if k + 2 < first || k > last + 2 {
                return (0.0, 0.0);
            }
            let (mut x, mut y, mut a, mut b) = (0., 0., 0., 0.);
            for (i, &(v, t)) in weighted.iter().enumerate() {
                let (sin, cos) = (TAU * k as f64 * i as f64 / n).sin_cos();
                x += v * cos;
                y -= v * sin;
                a += t * cos;
                b -= t * sin;
            }
            (x.hypot(y) * scale(k) / display_gain, a.hypot(b) * scale(k) / gain)
        })
        .collect();
    let mut column = PlotColumn::default();
    for (frequency, &(amplitude, _)) in spectrum.iter().enumerate() {
        if !inside(frequency) || frequency == 0 && !options.include_dc {
            continue;
        }
        let hz = frequency as f64 * step;
        let level = match FrequencyLevelUnit::try_from(options.level_unit).unwrap_or(FrequencyLevelUnit::Linear) {
            FrequencyLevelUnit::Db => 20.0 * amplitude.max(f64::MIN_POSITIVE).log10(),
            FrequencyLevelUnit::Dbu => 20.0 * (amplitude / SQRT_2 / 0.775).max(f64::MIN_POSITIVE).log10(),
            FrequencyLevelUnit::Dbm => 10.0 * (amplitude * amplitude / 100.0 / 0.001).max(f64::MIN_POSITIVE).log10(),
            _ => amplitude,
        };
        column.x.push(Value { kind: Some(value::Kind::Number(hz)) });
        column.y.push(NullableNumber { value: Some(level) });
    }
    if column.y.len() > bins {
        let width = column.y.len().div_ceil(bins);
        let mut reduced = PlotColumn::default();
        for (index, chunk) in column.y.chunks(width).enumerate() {
            let peak = chunk
                .iter()
                .enumerate()
                .max_by(|(_, left), (_, right)| left.value.unwrap_or_default().total_cmp(&right.value.unwrap_or_default()))
                .unwrap()
                .0;
            reduced.x.push(column.x[index * width + peak].clone());
            reduced.y.push(chunk[peak]);
        }
        column = reduced;
    }

    let mut stats = Spectrum::default();
    if count >= 4 && rows.iter().any(|r| r.1 != rows[0].1) {
        // Parseval: summing one-sided peak² / scale (1 at DC and Nyquist, 2
        // elsewhere) and dividing by ENBW = N Σw²/(Σw)² gives Σ(wx)²/Σw².
        // Evaluate that identity directly so display band limits never drop power.
        stats.rms = Some((energy / squared).sqrt());
        stats.dc = Some(dc);
        let enbw = n * (3.0 * (n - 1.0) / 8.0) / gain.powi(2);
        stats.lines(&spectrum, step, count, enbw, first.max(2)..=last);
    }
    Ok((column, count as u64, stats))
}

impl Spectrum {
    /// SFDR is 20 log10 of the fundamental peak amplitude divided by the
    /// largest other resolved tone, including harmonics, excluding DC.
    /// Integrate each Hann main lobe between its first nulls (±2 bins).
    fn lines(&mut self, bins: &[(f64, f64)], step: f64, n: usize, enbw: f64, band: std::ops::RangeInclusive<usize>) {
        let last = bins.len() - 1;
        let at = |i: usize| bins.get(i).map_or(0.0, |b| b.1);
        let highest = *band.end();
        // Compare like-scaled FFT coefficients even at the undoubled Nyquist endpoint.
        let height = |i| if i * 2 == n { 2. * at(i) } else { at(i) };
        let peaks = band.filter(|&i| height(i) > height(i - 1) && height(i) >= height(i + 1));
        let tone = |i: usize| {
            let (l, c, r) = (at(i - 1), at(i), at(i + 1));
            // Three-bin Hann interpolation, exact for a periodic Hann.
            let offset = if i == last { 0.0 } else { 2.0 * (r - l) / (l + 2.0 * c + r) };
            let center = i as f64 + offset;
            let power = (i - 2..=(i + 2).min(last))
                .filter(|&k| k > 0 && (k as f64 - center).abs() < 2.0)
                .map(|k| at(k).powi(2) / if k * 2 == n { 1.0 } else { 2.0 })
                .sum::<f64>()
                / enbw;
            (center, (power * if i * 2 == n { 1.0 } else { 2.0 }).sqrt())
        };
        let mut tones = peaks.map(tone).filter(|t| t.1 > 0.0).collect::<Vec<_>>();
        let Some(&(base, amp)) = tones.iter().max_by(|a, b| a.1.total_cmp(&b.1)) else { return };
        self.frequency = Some(base * step);
        self.magnitude = Some(amp);
        tones.retain(|&(f, v)| (f - base).abs() > 2.0 && v > amp * 1e-10);
        if let Some(&(f, v)) = tones.iter().max_by(|a, b| a.1.total_cmp(&b.1)) {
            self.spur = Some(f * step);
            self.sfdr = Some(20.0 * (amp / v).log10());
        }
        let limit = ((highest as f64 + 1e-6) / base).floor() as usize;
        // THD includes every resolved harmonic in band, even beyond the four
        // individually reported orders. A missing in-band line contributes zero.
        let mut sum = 0.0;
        for (i, h) in self.harmonics.iter_mut().enumerate() {
            if i + 2 <= limit {
                *h = Some(0.0);
            }
        }
        for (f, v) in tones {
            let order = (f / base).round() as usize;
            if order >= 2 && order <= limit && (f - base * order as f64).abs() <= 0.5 {
                let percent = 100.0 * v / amp;
                sum += percent * percent;
                if order <= 5 {
                    self.harmonics[order - 2] = Some(percent);
                }
            }
        }
        self.thd = (limit >= 2).then(|| sum.sqrt());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_tones_on_and_between_bins_survive_peak_reduction_and_db() {
        let n = 1024;
        for (base, spur) in [(73., 311.), (73.37, 311.42)] {
            let rows = (0..n)
                .map(|i| {
                    let wave = |f: f64| (TAU * f * i as f64 / n as f64).sin();
                    (i, 7. + 2. * wave(base) + 0.2 * wave(2. * base) + 0.1 * wave(3. * base) + 0.4 * wave(spur))
                })
                .collect::<Vec<_>>();
            for window in [FftWindow::Hann, FftWindow::Rectangular] {
                for (level, detrend) in [(FrequencyLevelUnit::Db, FftDetrend::None), (FrequencyLevelUnit::Linear, FftDetrend::Mean)] {
                    let options = PlotFftOptions {
                        window: window as i32,
                        level_unit: level as i32,
                        detrend: detrend as i32,
                        sample_rate_hz: Some(n as f64),
                        include_dc: true,
                        ..Default::default()
                    };
                    let (column, _, stats) = transform(&rows, &options, 1).unwrap();
                    assert_eq!(column.y.len(), 1);
                    let near = |v: Option<f64>, expected: f64, eps: f64| {
                        assert!((v.unwrap() - expected).abs() < eps, "{v:?} vs {expected} in {stats:?}")
                    };
                    near(stats.frequency, base, 0.002);
                    near(stats.magnitude, 2., 0.002);
                    near(stats.harmonics[0], 10., 0.01);
                    near(stats.harmonics[1], 5., 0.01);
                    near(stats.harmonics[2], 0., 0.001);
                    near(stats.harmonics[3], 0., 0.001);
                    near(stats.thd, 125_f64.sqrt(), 0.01);
                    near(stats.spur, spur, 0.002);
                    near(stats.sfdr, 20. * 5_f64.log10(), 0.01);
                    near(stats.dc, 7., 1e-5);
                    near(stats.rms, (49_f64 + (4. + 0.04 + 0.01 + 0.16) / 2.).sqrt(), 0.01);
                }
            }
        }
    }

    #[test]
    fn sfdr_includes_harmonics_and_nyquist_is_not_doubled() {
        let options = PlotFftOptions {
            sample_rate_hz: Some(256.),
            ..Default::default()
        };
        let rows = (0..256)
            .map(|i| {
                let t = TAU * 19. * i as f64 / 256.;
                (i, t.sin() + 0.1 * (2. * t).sin() + 0.05 * (6. * t).sin())
            })
            .collect::<Vec<_>>();
        let stats = transform(&rows, &options, 10).unwrap().2;
        assert!((stats.sfdr.unwrap() - 20.).abs() < 0.01);
        assert!((stats.spur.unwrap() - 38.).abs() < 0.001);
        assert!((stats.thd.unwrap() - 125_f64.sqrt()).abs() < 0.01);
        let rows = (0..256).map(|i| (i, if i % 2 == 0 { 3. } else { -3. })).collect::<Vec<_>>();
        let stats = transform(&rows, &options, 1).unwrap().2;
        assert_eq!(stats.frequency, Some(128.));
        assert!((stats.rms.unwrap() - 3.).abs() < 1e-10);
        assert!((stats.magnitude.unwrap() - 3.).abs() < 1e-4);
    }

    #[test]
    fn no_false_lines_from_dc_or_out_of_band_harmonics() {
        let mut options = PlotFftOptions {
            sample_rate_hz: Some(256.),
            include_dc: true,
            detrend: FftDetrend::None as i32,
            ..Default::default()
        };
        for rows in [vec![], vec![(0, 1.25); 256]] {
            assert_eq!(transform(&rows, &options, 4).unwrap().2, Spectrum::default());
        }
        let rows = (0..256).map(|i| (i, 1e4 + (TAU * 39. * i as f64 / 256.).cos())).collect::<Vec<_>>();
        let stats = transform(&rows, &options, 8).unwrap().2;
        assert_eq!(stats.harmonics, [Some(0.), Some(0.), None, None]);
        assert_eq!((stats.spur, stats.sfdr), (None, None));
        options.max_frequency_hz = Some(70.);
        let stats = transform(&rows, &options, 8).unwrap().2;
        assert_eq!((stats.thd, stats.harmonics), (None, [None; 4]));
    }
}
