/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Charger Measurement Rows and Their Shared Document Sections

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::device::Bench;
use crate::device::Reading;
use crate::{settings, suites};
use dokime::Result;
use dokime::documents::{Document, Section, TimeSeries, Trace, Xy};
use dokime::operations::Context;
use dokime::plugin::{Observer, Sampling};
use dokime::templates::TemplateStream;

/* === Constants === */

// Every Charger Procedure Shares the One Plugin Measurement Stream.
pub const SAMPLES: &str = "obc.measurement";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// One Charger Sample: AC Input Waveform, RMS Values and DC Output.
#[derive(dokime::Row)]
#[dokime(package = "obc")]
pub struct Measurement {
    pub sample_index: i64,
    pub elapsed_s: f64,
    pub voltage_v: f64,
    pub current_a: f64,
    pub voltage_rms_v: f64,
    pub current_rms_a: f64,
    pub frequency_hz: f64,
    pub phase_deg: f64,
    pub input_power_w: f64,
    pub dc_voltage_v: f64,
    pub dc_current_a: f64,
    pub phase: String,
}

/// Reads the Execution's Bench Once per Sample.
#[derive(Default)]
pub struct MeasurementObserver;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Sampling for MeasurementObserver {
    type Row = Measurement;
    const IDENTIFIER: Option<&'static str> = Some("measurement");
    const LABEL: Option<&'static str> = Some("Charger Measurements");
    const INTERVAL_SETTING: &'static str = settings::SAMPLE_INTERVAL;
}

impl Observer for MeasurementObserver {
    async fn sample(&mut self, ctx: &Context) -> Result<Measurement> {
        if !suites::captures(ctx) {
            return Ok(Measurement::default());
        }
        let (index, reading, phase) = ctx.get::<Bench>()?.sample();
        Ok(Measurement::new(index, reading, phase))
    }
}

impl Measurement {
    pub fn new(index: u64, reading: Reading, phase: &str) -> Self {
        Self {
            sample_index: index as i64,
            elapsed_s: reading.elapsed_s,
            voltage_v: reading.voltage_v,
            current_a: reading.current_a,
            voltage_rms_v: reading.voltage_rms_v,
            current_rms_a: reading.current_rms_a,
            frequency_hz: reading.frequency_hz,
            phase_deg: reading.phase_deg,
            input_power_w: reading.input_power_w,
            dc_voltage_v: reading.dc_voltage_v,
            dc_current_a: reading.dc_current_a,
            phase: phase.into(),
        }
    }
}

/* === Public Functions === */

pub fn catalog() -> TemplateStream {
    TemplateStream::observer::<MeasurementObserver>()
}

/// AC Waveforms Against Model Time and the Battery Charging Outputs.
pub fn document(id: &str, title: &str) -> Document {
    let waveforms = [
        ("voltage_v", "Voltage", "V", "Instantaneous AC input voltage against model time."),
        ("current_a", "Current", "A", "Instantaneous AC input current against model time."),
    ];
    let charts = waveforms.map(|(name, label, unit, description)| {
        Xy {
            label: label.into(),
            id: format!("{id}.{name}"),
            description: description.into(),
            x: Some(MeasurementObserver::field("elapsed_s")),
            y: vec![Trace::from(MeasurementObserver::field(name))],
            unit: unit.into(),
            ..Default::default()
        }
        .into()
    });
    let waveforms = Section {
        id: format!("{id}.waveforms"),
        cards: charts.into(),
        ..Section::new("AC Waveforms")
    };
    Document {
        id: format!("{id}.report"),
        sections: vec![waveforms, charging(id)],
        ..Document::new(title)
    }
}

/// Battery Voltage, Charging Current and AC Input Power Over Time.
pub fn charging(id: &str) -> Section {
    let outputs = [
        ("dc_voltage_v", "Battery Voltage", "V", "DC voltage the charger applies to the battery."),
        ("dc_current_a", "Charging Current", "A", "DC current the charger drives into the battery."),
        ("input_power_w", "AC Input Power", "W", "Real power the charger draws from the AC supply."),
    ];
    let charts = outputs.map(|(name, label, unit, description)| {
        TimeSeries {
            label: label.into(),
            id: format!("{id}.{name}"),
            description: description.into(),
            y: vec![Trace::from(MeasurementObserver::field(name))],
            unit: unit.into(),
            ..Default::default()
        }
        .into()
    });
    Section {
        id: format!("{id}.charging"),
        cards: charts.into(),
        ..Section::new("Battery Charging")
    }
}

/* === Private Functions === */

/* === Tests === */
