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
use dokime::plugin::{Observer, Schedule};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// One charger sample: AC input waveform, RMS values and DC output.
#[derive(dokime::Stream)]
#[dokime(package = "obc", label = "Charger Measurements")]
pub struct Measurement {
    #[dokime(label = "Sample")]
    pub sample_index: i64,
    #[dokime(label = "Elapsed Time", unit = "s")]
    pub elapsed_s: f64,
    #[dokime(label = "AC Voltage", unit = "V")]
    pub voltage_v: f64,
    #[dokime(label = "AC Current", unit = "A")]
    pub current_a: f64,
    #[dokime(label = "RMS Voltage", unit = "V")]
    pub voltage_rms_v: f64,
    #[dokime(label = "RMS Current", unit = "A")]
    pub current_rms_a: f64,
    #[dokime(label = "Supply Frequency", unit = "Hz")]
    pub frequency_hz: f64,
    #[dokime(label = "Phase Angle", unit = "°")]
    pub phase_deg: f64,
    #[dokime(label = "AC Input Power", unit = "W")]
    pub input_power_w: f64,
    #[dokime(label = "Battery Voltage", unit = "V")]
    pub dc_voltage_v: f64,
    #[dokime(label = "Charging Current", unit = "A")]
    pub dc_current_a: f64,
    #[dokime(label = "Charging Phase")]
    pub phase: String,
}

/// Reads the Execution's Bench Once per Sample.
#[derive(Default)]
pub struct MeasurementObserver;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Schedule for MeasurementObserver {
    const INTERVAL_SETTING: &'static str = settings::SAMPLE_INTERVAL;
}

impl Observer for MeasurementObserver {
    type Streams = Measurement;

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

/// AC Waveforms Against Model Time and the Battery Charging Outputs.
pub fn document(id: &str, title: &str) -> Document {
    let waveforms = [
        ("voltage_v", "Voltage", Measurement::voltage_v(), "Instantaneous AC input voltage against model time."),
        ("current_a", "Current", Measurement::current_a(), "Instantaneous AC input current against model time."),
    ];
    let charts = waveforms.map(|(name, label, field, description)| {
        Xy {
            label: label.into(),
            identifier: format!("{id}.{name}"),
            description: description.into(),
            x: Some(Measurement::elapsed_s().into()),
            y: vec![Trace::from(field)],
            ..Default::default()
        }
        .into()
    });
    let waveforms = Section {
        identifier: format!("{id}.waveforms"),
        cards: charts.into(),
        ..Section::new("AC Waveforms")
    };
    Document {
        identifier: format!("{id}.report"),
        sections: vec![waveforms, charging(id)],
        ..Document::new(title)
    }
}

/// Battery Voltage, Charging Current and AC Input Power Over Time.
pub fn charging(id: &str) -> Section {
    let outputs = [
        ("dc_voltage_v", "Battery Voltage", Measurement::dc_voltage_v(), "DC voltage the charger applies to the battery."),
        ("dc_current_a", "Charging Current", Measurement::dc_current_a(), "DC current the charger drives into the battery."),
        ("input_power_w", "AC Input Power", Measurement::input_power_w(), "Real power the charger draws from the AC supply."),
    ];
    let charts = outputs.map(|(name, label, field, description)| {
        TimeSeries {
            label: label.into(),
            identifier: format!("{id}.{name}"),
            description: description.into(),
            y: vec![Trace::from(field)],
            ..Default::default()
        }
        .into()
    });
    Section {
        identifier: format!("{id}.charging"),
        cards: charts.into(),
        ..Section::new("Battery Charging")
    }
}

/* === Private Functions === */

/* === Tests === */
