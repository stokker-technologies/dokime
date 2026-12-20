/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Plot Families, Plot Load and Thermal Survey

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::sync::{Mutex, PoisonError};

// Third Party Imports

// Local Imports
use crate::device::{Bench, Power};
use crate::records::charger;
use crate::settings;
use crate::streams::measurement::{self, MeasurementObserver, SAMPLES, charging};
use crate::suites::{self, read_supply, supply, timing};
use dokime::documents::{
    Bar, BoxPlot, Contour, Document, FrequencySeries, Grid, GridChart, Histogram, Pie, Records, Section, TimeSeries, Trace, Trajectory, Xy,
};
use dokime::operations;
use dokime::plugin::{Criterion, Handler, Observer, Prompt, Record, Sampling, Step, Template, TemplateStream};
use dokime::templates::Context;
use dokime::{
    ContourRender, DataExpression, GridAxisEntry, PlotStyle, PromptAction, PromptArchetype, Reduction, ReferenceBand, ReferenceLine,
    Result, Value, XyInterval, data_expression, value,
};

/* === Constants === */

pub const TEMPLATE: &str = "obc.benchmark.plots";
const STARTED: &str = "obc.benchmark.plots.started";
const COMPLETED: &str = "obc.benchmark.plots.completed";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(dokime::Record)]
#[dokime(package = "obc")]
pub struct PlotConfirmation {
    pub accepted: bool,
}

#[derive(dokime::Row)]
#[dokime(package = "obc")]
pub struct Survey {
    pub sweep: f64,
    pub module: f64,
    pub sensor: f64,
    pub rise_k: f64,
}
struct Scan {
    point: Mutex<u64>,
}

/// Scans the Thermal Channels Point by Point While the Bench Runs.
#[derive(Default)]
pub struct SurveyObserver;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Sampling for SurveyObserver {
    type Row = Survey;
    const IDENTIFIER: Option<&'static str> = Some("survey");
    const LABEL: Option<&'static str> = Some("Thermal Channel Survey");
    const INTERVAL_SETTING: &'static str = settings::SAMPLE_INTERVAL;
}

impl Observer for SurveyObserver {
    async fn sample(&mut self, ctx: &operations::Context) -> Result<Survey> {
        if !suites::captures(ctx) {
            return Ok(Survey::default());
        }
        let scan = ctx.get::<Scan>()?;
        let point = {
            let mut point = scan.point.lock().unwrap_or_else(PoisonError::into_inner);
            let next = *point;
            *point += 1;
            next
        };
        let sweep = (point / 32) as f64;
        let module = ((point % 32) / 8) as f64;
        let sensor = (point % 8) as f64;
        let bench = ctx.get::<Bench>()?;
        let charger = bench.charger();
        let load = if charger.power == Power::Running { charger.reading(bench.now_s()).input_power_w / 600.0 } else { 0.0 };
        Ok(Survey {
            sweep,
            module,
            sensor,
            rise_k: module * 1.5 + sensor * 0.4 + 12.0 * load * (1.0 - (-sweep / 20.0).exp()),
        })
    }
}

/* === Public Functions === */

pub fn contracts() -> Record<PlotConfirmation> {
    Record::new("confirmation_record", "Plot Inputs Confirmed")
}
pub fn prompt() -> Prompt {
    Prompt {
        archetype: PromptArchetype::Confirmation,
        actions: vec![PromptAction::new("yes", "Yes"), PromptAction::new("no", "No")],
        ..Prompt::new("confirm", "Confirm Plot Inputs", "Do the Signal Maps and Traces Look Plausible?")
    }
}
pub fn template() -> Template {
    Template {
        id: "plots".into(),
        label: "Plot Families".into(),
        description: "Capture signal maps, traces and a thermal survey that exercise every plot family.".into(),
        tags: vec!["bench".into(), "plots".into()],
        parameters: supply().into_iter().chain(timing("Capture Duration", 0.25)).collect(),
        records: charger::catalog().into_iter().chain([contracts().into()]).collect(),
        prompts: vec![prompt()],
        streams: vec![measurement::catalog(), TemplateStream::observer::<SurveyObserver>()],
        initialize: Some(Handler::new(initialize)),
        steps: vec![
            Step {
                id: "capture".into(),
                ..Step::new("Capture Plot Inputs", capture)
            },
            Step {
                id: "confirmation".into(),
                ..Step::new("Confirm Plot Inputs", confirmation)
            },
        ],
        criteria: vec![Criterion {
            id: "captured".into(),
            ..Criterion::new("Plot Inputs Captured", captured)
        }],
        cleanup: Some(Handler::new(cleanup)),
        documents: vec![document().into()],
        ..Template::of::<()>()
    }
}
async fn initialize(ctx: &Context) -> Result<()> {
    ctx.set(Scan { point: Mutex::new(0) });
    suites::open(ctx, read_supply(ctx)?, Some(ctx.parameter("sample_interval_s")?)).await?;
    Ok(())
}
async fn capture(ctx: &Context) -> Result<()> {
    let bench = ctx.get::<Bench>()?;
    bench.start()?;
    ctx.record(&charger::started(), charger::Started { note: "Plot Capture Energized".into() }).await?;
    let samples = bench.samples_for(ctx.parameter("duration_s")?)?;
    bench.sequence(samples / 2, samples);
    suites::wait(ctx, &bench, samples).await
}
async fn confirmation(ctx: &Context) -> Result<()> {
    let answer = ctx.prompt(prompt(), &[]).await?;
    let accepted = answer == "Yes";
    let bench = ctx.get::<Bench>()?;
    ctx.record(
        &charger::completed(),
        charger::Completed {
            sample_count: bench.index(),
            prompt_action: answer.clone(),
            operator_note: String::new(),
            accepted: accepted && bench.fault().is_none(),
        },
    )
    .await?;
    ctx.record(&contracts(), PlotConfirmation { accepted }).await?;
    Ok(())
}
async fn captured(ctx: &Context) -> Result<bool> {
    let confirmed = charger::last(ctx, &contracts()).await?.is_some_and(|record| record.accepted);
    Ok(confirmed && suites::sample_count(ctx, SAMPLES).await? > 0)
}
async fn cleanup(ctx: &Context) -> Result<()> {
    ctx.get::<Bench>()?.stop();
    Ok(())
}
/// All Ten Plot Families and One Hundred Independent Time Series.
pub fn document() -> Document {
    let field = MeasurementObserver::field;
    let nominal = ReferenceBand {
        center: Some(parameter("ac_voltage_v")),
        tolerance: Some(DataExpression {
            kind: Some(data_expression::Kind::Literal(Value { kind: Some(value::Kind::Number(23.0)) })),
            ..Default::default()
        }),
        label: "Nominal RMS ±23 V".into(),
        ..Default::default()
    };
    let voltage = TimeSeries {
        label: "AC Voltage".into(),
        id: "obc.benchmark.plots.signals".into(),
        y: vec![Trace::from(field("voltage_v")), Trace::from(field("voltage_rms_v"))],
        unit: "V".into(),
        style: PlotStyle::LinePoints,
        markers: vec![STARTED.into(), COMPLETED.into()],
        reference_bands: vec![nominal],
        ..Default::default()
    };
    let timeline = Section {
        id: "obc.benchmark.plots.timeline".into(),
        cards: vec![voltage.into()],
        ..Section::new("Signal Timeline")
    };

    // Scattered Electrical Samples and the Independent Thermal Survey
    let surface = Contour {
        label: "Input Power Map".into(),
        id: "obc.benchmark.plots.power_map".into(),
        x: Some(field("voltage_v")),
        y: vec![Trace {
            z: Some(field("input_power_w")),
            ..Trace::from(field("current_a"))
        }],
        unit: "W".into(),
        columns: Some(6),
        reduction: Some(Reduction::Mean),
        render: ContourRender::Bands,
        ..Default::default()
    };
    let trajectory = Trajectory {
        label: "Electrical Trajectory".into(),
        id: "obc.benchmark.plots.trajectory".into(),
        x: Some(field("voltage_v")),
        y: vec![Trace::from(field("current_a"))],
        unit: "A".into(),
        columns: Some(6),
        ..Default::default()
    };
    let survey = Grid {
        row: Some(SurveyObserver::field("module")),
        column: Some(SurveyObserver::field("sensor")),
        frame: Some(SurveyObserver::field("sweep")),
        rows: ["A", "B", "C", "D"].iter().enumerate().map(|(index, name)| axis(index, format!("Module {name}"))).collect(),
        columns: (0..8).map(|index| axis(index, format!("Sensor {}", index + 1))).collect(),
        summary_label: "Total Rise".into(),
        ..Default::default()
    };
    let grid = GridChart {
        label: "Channel Survey".into(),
        id: "obc.benchmark.plots.channel_survey".into(),
        y: vec![Trace::from(SurveyObserver::field("rise_k"))],
        unit: "K".into(),
        columns: Some(12),
        reduction: Some(Reduction::Mean),
        grid: Some(survey),
        ..Default::default()
    };
    let maps = Section {
        id: "obc.benchmark.plots.maps".into(),
        cards: vec![surface.into(), trajectory.into(), grid.into()],
        ..Section::new("Signal Maps")
    };

    let voltages = Histogram {
        label: "Voltage Distribution".into(),
        id: "obc.benchmark.plots.voltage_distribution".into(),
        y: vec![Trace::from(field("voltage_v"))],
        unit: "V".into(),
        ..Default::default()
    };
    let currents = Histogram {
        label: "Current Distribution".into(),
        id: "obc.benchmark.plots.current_distribution".into(),
        y: vec![Trace::from(field("current_a"))],
        unit: "A".into(),
        ..Default::default()
    };
    let by_phase = BoxPlot {
        label: "Voltage by Phase".into(),
        id: "obc.benchmark.plots.voltage_by_phase".into(),
        y: vec![Trace::from(field("voltage_v"))],
        unit: "V".into(),
        series_by: Some(field("phase")),
        ..Default::default()
    };
    let spectrum = FrequencySeries {
        label: "Voltage Spectrum".into(),
        id: "obc.benchmark.plots.spectrum".into(),
        y: vec![Trace::from(field("voltage_v"))],
        unit: "V".into(),
        sample_rate_hz: Some(1000.0),
        ..Default::default()
    };
    let distributions = Section {
        id: "obc.benchmark.plots.distributions".into(),
        cards: vec![voltages.into(), currents.into(), by_phase.into(), spectrum.into()],
        ..Section::new("Signal Distributions")
    };

    let means = Bar {
        label: "Mean Signal by Phase".into(),
        id: "obc.benchmark.plots.mean_signal_by_phase".into(),
        x: Some(field("phase")),
        y: vec![Trace::from(field("voltage_v").mean()), Trace::from(field("voltage_rms_v").mean())],
        unit: "V".into(),
        ..Default::default()
    };
    let counts = Bar {
        label: "Sample Count by Phase".into(),
        id: "obc.benchmark.plots.sample_count_by_phase".into(),
        x: Some(field("phase")),
        y: vec![Trace::from(field("sample_index").count())],
        unit: "samples".into(),
        ..Default::default()
    };
    let share = Pie {
        label: "Samples by Phase".into(),
        id: "obc.benchmark.plots.phase_share".into(),
        x: Some(field("phase")),
        y: vec![Trace::from(field("sample_index").count())],
        unit: "samples".into(),
        hole: Some(0.5),
        ..Default::default()
    };
    let totals = Bar {
        label: "Phase Sample Totals".into(),
        id: "obc.benchmark.plots.phase_totals".into(),
        x: Some(field("phase")),
        y: vec![Trace::from(field("sample_index").count())],
        unit: "samples".into(),
        pareto: true,
        ..Default::default()
    };
    let correlation = Xy {
        label: "Signal Correlation".into(),
        id: "obc.benchmark.plots.signal_correlation".into(),
        x: Some(field("voltage_v")),
        y: vec![Trace::from(field("current_a"))],
        unit: "A".into(),
        style: PlotStyle::Points,
        series_by: Some(field("phase")),
        interval: Some(XyInterval::Sigma),
        ..Default::default()
    };
    let breakdown = Section {
        id: "obc.benchmark.plots.breakdown".into(),
        cards: vec![means.into(), counts.into(), share.into(), totals.into(), correlation.into()],
        ..Section::new("Phase Breakdown")
    };

    let limit = ReferenceLine {
        value: Some(parameter("current_limit_a")),
        label: "RMS Current Limit".into(),
        ..Default::default()
    };
    let current = TimeSeries {
        label: "AC Current".into(),
        id: "obc.benchmark.plots.current".into(),
        y: vec![Trace::from(field("current_a")), Trace::from(field("current_rms_a"))],
        unit: "A".into(),
        reference_lines: vec![limit],
        ..Default::default()
    };
    let ac_current = Section {
        id: "obc.benchmark.plots.ac_current".into(),
        cards: vec![current.into()],
        ..Section::new("AC Current")
    };
    let records = Records {
        id: "obc.benchmark.plots.records".into(),
        ..Default::default()
    };
    let evidence = Section {
        id: "obc.benchmark.plots.evidence".into(),
        cards: vec![records.into()],
        ..Section::new("Evidence")
    };

    let signals = (0..100).map(|index| {
        TimeSeries {
            label: format!("Signal {}", index + 1),
            id: format!("{TEMPLATE}.signal_{index}"),
            y: vec![Trace::from(field("voltage_v"))],
            unit: "V".into(),
            ..Default::default()
        }
        .into()
    });
    let load = Section {
        id: format!("{TEMPLATE}.load"),
        cards: signals.collect(),
        ..Section::new("Plot Load")
    };
    Document {
        id: "obc.benchmark.plots.report".into(),
        sections: vec![timeline, maps, distributions, breakdown, ac_current, charging(TEMPLATE), evidence, load],
        ..Document::new("Plot Families")
    }
}

fn parameter(name: &str) -> DataExpression {
    DataExpression {
        kind: Some(data_expression::Kind::Parameter(name.into())),
        ..Default::default()
    }
}

fn axis(index: usize, label: String) -> GridAxisEntry {
    GridAxisEntry {
        key: index.to_string(),
        label,
        order: index as i32,
        ..Default::default()
    }
}

/* === Private Functions === */

/* === Tests === */
