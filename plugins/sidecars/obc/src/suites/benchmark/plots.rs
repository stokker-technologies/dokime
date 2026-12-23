/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Plot Bench: Every Plot Kind, Plot Load and Thermal Survey

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::sync::{Mutex, PoisonError};

// Third Party Imports

// Local Imports
use crate::device::{Bench, Power};
use crate::records::charger::{self, Completed, Started};
use crate::settings;
use crate::streams::measurement::{Measurement, MeasurementObserver, charging};
use crate::suites::{self, SimulationParameters, SupplyParameters};
use dokime::documents::{
    Bar, BoxPlot, Contour, Document, FrequencySeries, Grid, GridChart, HeatStrip, Histogram, Pie, Records, Section, TimeSeries, Trace,
    Trajectory, Xy,
};
use dokime::operations;
use dokime::plugin::{Criterion, Handler, Observer, ObserverType, Prompt, Schedule, Step, Template, TemplateParameters};
use dokime::templates::Context;
use dokime::{
    AxisScale, BarArrangement, ColorScale, ContourRender, DataExpression, GridAxisEntry, PlotStyle, PromptAction, PromptArchetype, Record,
    Reduction, ReferenceBand, ReferenceLine, Result, TraceAxis, XyInterval, data_expression,
};

/* === Constants === */

pub const TEMPLATE: &str = "obc.benchmark.plots";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(dokime::Parameters)]
struct PlotsParameters {
    #[dokime(flatten)]
    supply: SupplyParameters,
    #[dokime(label = "Capture Duration", unit = "s", default = 0.25, min = 0.0001)]
    duration_s: f64,
    #[dokime(flatten)]
    simulation: SimulationParameters,
}

#[derive(dokime::Record)]
#[dokime(package = "obc", label = "Plot Inputs Confirmed")]
pub struct PlotConfirmation {
    #[dokime(label = "Accepted")]
    pub accepted: bool,
}

#[derive(dokime::Stream)]
#[dokime(package = "obc", label = "Thermal Channel Survey")]
pub struct Survey {
    #[dokime(label = "Sweep")]
    pub sweep: f64,
    #[dokime(label = "Module")]
    pub module: f64,
    #[dokime(label = "Sensor")]
    pub sensor: f64,
    #[dokime(label = "Temperature Rise", unit = "K")]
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

impl Schedule for SurveyObserver {
    const INTERVAL_SETTING: &'static str = settings::SAMPLE_INTERVAL;
}

impl Observer for SurveyObserver {
    type Streams = Survey;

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

pub fn prompt() -> Prompt {
    Prompt {
        archetype: PromptArchetype::Confirmation,
        actions: vec![PromptAction::new("yes", "Yes"), PromptAction::new("no", "No")],
        ..Prompt::new("confirm", "Confirm Plot Inputs", "Do the Signal Maps and Traces Look Plausible?")
    }
}
pub fn template() -> Template {
    Template {
        identifier: "plots".into(),
        label: "Plot Bench".into(),
        description: "Capture simulated charger signals and a thermal survey that draw every plot kind with its options.".into(),
        tags: vec!["bench".into(), "plots".into()],
        parameters: TemplateParameters::of::<PlotsParameters>(),
        records: charger::catalog().into_iter().chain([PlotConfirmation::record().into()]).collect(),
        prompts: vec![prompt()],
        observers: vec![ObserverType::of::<MeasurementObserver>(), ObserverType::of::<SurveyObserver>()],
        initialize: Some(Handler::new(initialize)),
        steps: vec![
            Step {
                identifier: "capture".into(),
                ..Step::new("Capture Plot Inputs", capture)
            },
            Step {
                identifier: "confirmation".into(),
                ..Step::new("Confirm Plot Inputs", confirmation)
            },
        ],
        criteria: vec![Criterion {
            identifier: "captured".into(),
            ..Criterion::new("Plot Inputs Captured", captured)
        }],
        cleanup: Some(Handler::new(cleanup)),
        execution_document: Some(document().into()),
        ..Template::of::<()>()
    }
}
async fn initialize(ctx: &Context) -> Result<()> {
    ctx.set(Scan { point: Mutex::new(0) });
    let parameters = ctx.parameters::<PlotsParameters>()?;
    suites::open(ctx, parameters.supply.into(), Some(parameters.simulation.sample_interval_s)).await
}
async fn capture(ctx: &Context) -> Result<()> {
    let bench = ctx.get::<Bench>()?;
    bench.start()?;
    ctx.record(Started { note: "Plot Capture Energized".into() }).await?;
    let samples = bench.samples_for(ctx.parameters::<PlotsParameters>()?.duration_s)?;
    bench.sequence(samples / 2, samples);
    suites::wait(ctx, &bench, samples).await
}
async fn confirmation(ctx: &Context) -> Result<()> {
    let answer = ctx.prompt(prompt(), &[]).await?;
    let accepted = answer == "Yes";
    let bench = ctx.get::<Bench>()?;
    ctx.record(Completed {
        sample_count: bench.index(),
        prompt_action: answer.clone(),
        operator_note: String::new(),
        accepted: accepted && bench.fault().is_none(),
    })
    .await?;
    ctx.record(PlotConfirmation { accepted }).await?;
    Ok(())
}
async fn captured(ctx: &Context) -> Result<bool> {
    let confirmed = ctx.records(PlotConfirmation::record()).last_or_none().await?.is_some_and(|record| record.accepted);
    Ok(confirmed && suites::sample_count(ctx).await? > 0)
}
async fn cleanup(ctx: &Context) -> Result<()> {
    ctx.get::<Bench>()?.stop();
    Ok(())
}
/// Every Plot Kind With Its Options, Aggregates and Arithmetic, Plus One Hundred Independent Time Series.
pub fn document() -> Document {
    let apparent_power = (Measurement::voltage_rms_v() * Measurement::current_rms_a()).label("Apparent Power");
    let dc_power = (Measurement::dc_voltage_v() * Measurement::dc_current_a()).label("DC Output Power");

    // Time Series: Markers, Bands, Lines, a Right Axis, Series Splits, Log Scale and Arithmetic
    let nominal = ReferenceBand {
        center: Some(parameter("ac_voltage_v")),
        tolerance: Some(23.0.into()),
        label: "Nominal RMS ±23 V".into(),
        ..Default::default()
    };
    let voltage = TimeSeries {
        label: "AC Voltage".into(),
        identifier: format!("{TEMPLATE}.signals"),
        description: "Instantaneous and RMS AC voltage with start and completion markers and the nominal ±23 V band.".into(),
        y: vec![Trace::from(Measurement::voltage_v()), Trace::from(Measurement::voltage_rms_v())],
        style: PlotStyle::LinePoints,
        markers: vec![Started::record().into(), Completed::record().into()],
        reference_bands: vec![nominal],
        ..Default::default()
    };
    let limit = ReferenceLine {
        value: Some(parameter("current_limit_a")),
        label: "RMS Current Limit".into(),
        ..Default::default()
    };
    let current = TimeSeries {
        label: "AC Current and Input Power".into(),
        identifier: format!("{TEMPLATE}.current"),
        description: "Instantaneous and RMS AC current against the current limit, with AC input power on the right axis.".into(),
        y: vec![
            Trace::from(Measurement::current_a()),
            Trace::from(Measurement::current_rms_a()),
            Trace {
                axis: TraceAxis::Right,
                ..Trace::from(Measurement::input_power_w())
            },
        ],
        unit: "A".into(),
        reference_lines: vec![limit],
        ..Default::default()
    };
    let by_phase = TimeSeries {
        label: "RMS Voltage by Phase".into(),
        identifier: format!("{TEMPLATE}.voltage_by_phase_series"),
        description: "RMS voltage as a step line per charging phase, thinned to 500 displayed points.".into(),
        y: vec![Trace::from(Measurement::voltage_rms_v())],
        style: PlotStyle::Step,
        series_by: Some(Measurement::phase().into()),
        display_points: Some(500),
        ..Default::default()
    };
    let deviation = TimeSeries {
        label: "Deviation From Median".into(),
        identifier: format!("{TEMPLATE}.deviation"),
        description: "How far the RMS voltage sits from its whole-run median at each sample.".into(),
        y: vec![Trace::from((Measurement::voltage_rms_v() - Measurement::voltage_rms_v().median()).label("RMS Voltage − Median"))],
        unit: "V".into(),
        ..Default::default()
    };
    let apparent = TimeSeries {
        label: "Apparent Power".into(),
        identifier: format!("{TEMPLATE}.apparent_power"),
        description: "Apparent power, RMS voltage times RMS current, on a logarithmic axis.".into(),
        y: vec![Trace::from(apparent_power.clone())],
        unit: "VA".into(),
        style: PlotStyle::Points,
        y_scale: AxisScale::Log,
        ..Default::default()
    };
    let time_series = Section {
        identifier: format!("{TEMPLATE}.time_series"),
        cards: vec![voltage.into(), current.into(), by_phase.into(), deviation.into(), apparent.into()],
        ..Section::new("Time Series")
    };

    // Frequency Series: Linear and Log Scales
    let spectrum = FrequencySeries {
        label: "Voltage Spectrum".into(),
        identifier: format!("{TEMPLATE}.spectrum"),
        description: "Frequency content of the instantaneous AC voltage.".into(),
        y: vec![Trace::from(Measurement::voltage_v())],
        sample_rate_hz: Some(1000.0),
        ..Default::default()
    };
    let harmonics = FrequencySeries {
        label: "Current Harmonics".into(),
        identifier: format!("{TEMPLATE}.harmonics"),
        description: "Frequency content of the AC current on log-log axes, with the supply frequency marked.".into(),
        y: vec![Trace::from(Measurement::current_a())],
        style: PlotStyle::Step,
        x_scale: AxisScale::Log,
        y_scale: AxisScale::Log,
        sample_rate_hz: Some(1000.0),
        input_samples: Some(1024),
        reference_lines: vec![ReferenceLine {
            value: Some(parameter("frequency_hz")),
            label: "Supply Frequency".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let frequency = Section {
        identifier: format!("{TEMPLATE}.frequency"),
        cards: vec![spectrum.into(), harmonics.into()],
        ..Section::new("Frequency Series")
    };

    // XY and Trajectory: Series Splits, Sigma Intervals, Colour Scales and Arithmetic Axes
    let correlation = Xy {
        label: "Signal Correlation".into(),
        identifier: format!("{TEMPLATE}.signal_correlation"),
        description: "Instantaneous current against voltage per charging phase, with a one-sigma interval.".into(),
        x: Some(Measurement::voltage_v().into()),
        y: vec![Trace::from(Measurement::current_a())],
        style: PlotStyle::Points,
        series_by: Some(Measurement::phase().into()),
        interval: Some(XyInterval::Sigma),
        ..Default::default()
    };
    let conversion = Xy {
        label: "Conversion".into(),
        identifier: format!("{TEMPLATE}.conversion"),
        description: "DC output power against AC input power, coloured by elapsed time.".into(),
        x: Some(Measurement::input_power_w().into()),
        y: vec![Trace {
            color: Some(Measurement::elapsed_s().into()),
            color_scale: ColorScale::Viridis,
            ..Trace::from(dc_power.clone())
        }],
        unit: "W".into(),
        style: PlotStyle::Points,
        display_points: Some(2000),
        ..Default::default()
    };
    let trajectory = Trajectory {
        label: "Electrical Trajectory".into(),
        identifier: format!("{TEMPLATE}.trajectory"),
        description: "The path the instantaneous voltage and current trace through each AC cycle.".into(),
        x: Some(Measurement::voltage_v().into()),
        y: vec![Trace::from(Measurement::current_a())],
        columns: Some(6),
        ..Default::default()
    };
    let phase_trajectory = Trajectory {
        label: "Trajectory by Phase".into(),
        identifier: format!("{TEMPLATE}.phase_trajectory"),
        description: "RMS current against RMS voltage per charging phase, with a band around the current limit.".into(),
        x: Some(Measurement::voltage_rms_v().into()),
        y: vec![Trace::from(Measurement::current_rms_a())],
        series_by: Some(Measurement::phase().into()),
        style: PlotStyle::LinePoints,
        columns: Some(6),
        reference_bands: vec![ReferenceBand {
            center: Some(parameter("current_limit_a")),
            tolerance: Some(0.5.into()),
            label: "Current Limit ±0.5 A".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let relations = Section {
        identifier: format!("{TEMPLATE}.relations"),
        cards: vec![correlation.into(), conversion.into(), trajectory.into(), phase_trajectory.into()],
        ..Section::new("XY and Trajectory")
    };

    // Contour, Heat Strip and Grid: Bands, Cells, Reductions and Survey Frames
    let surface = Contour {
        label: "Input Power Map".into(),
        identifier: format!("{TEMPLATE}.power_map"),
        description: "Mean AC input power over the voltage and current plane, drawn as bands.".into(),
        x: Some(Measurement::voltage_v().into()),
        y: vec![Trace {
            z: Some(Measurement::input_power_w().into()),
            ..Trace::from(Measurement::current_a())
        }],
        unit: "W".into(),
        columns: Some(6),
        reduction: Some(Reduction::Mean),
        render: ContourRender::Bands,
        ..Default::default()
    };
    let peaks = Contour {
        label: "Peak DC Output Map".into(),
        identifier: format!("{TEMPLATE}.dc_map"),
        description: "Peak DC output power over the RMS voltage and current plane, drawn as cells.".into(),
        x: Some(Measurement::voltage_rms_v().into()),
        y: vec![Trace {
            z: Some(dc_power),
            color_scale: ColorScale::Inferno,
            ..Trace::from(Measurement::current_rms_a())
        }],
        unit: "W".into(),
        columns: Some(6),
        reduction: Some(Reduction::Max),
        render: ContourRender::Cells,
        ..Default::default()
    };
    let latest = HeatStrip {
        label: "Latest Rise by Sensor".into(),
        identifier: format!("{TEMPLATE}.latest_rise"),
        description: "Latest temperature rise of each sensor, one strip per module.".into(),
        y: vec![Trace::from(Survey::rise_k())],
        cells: Some(Survey::sensor().into()),
        facet: Some(Survey::module().into()),
        columns: Some(6),
        ..Default::default()
    };
    let peak = HeatStrip {
        label: "Peak Rise by Module".into(),
        identifier: format!("{TEMPLATE}.peak_rise"),
        description: "Highest temperature rise each module reached in the survey.".into(),
        y: vec![Trace {
            color_scale: ColorScale::Cividis,
            ..Trace::from(Survey::rise_k())
        }],
        cells: Some(Survey::module().into()),
        reduction: Some(Reduction::Max),
        columns: Some(6),
        ..Default::default()
    };
    let channels = Grid {
        row: Some(Survey::module().into()),
        column: Some(Survey::sensor().into()),
        frame: Some(Survey::sweep().into()),
        rows: ["A", "B", "C", "D"].iter().enumerate().map(|(index, name)| axis(index, format!("Module {name}"))).collect(),
        columns: (0..8).map(|index| axis(index, format!("Sensor {}", index + 1))).collect(),
        summary_label: "Total Rise".into(),
        ..Default::default()
    };
    let grid = GridChart {
        label: "Channel Survey".into(),
        identifier: format!("{TEMPLATE}.channel_survey"),
        description: "Mean temperature rise per module and sensor, one frame per survey sweep.".into(),
        y: vec![Trace::from(Survey::rise_k())],
        columns: Some(12),
        reduction: Some(Reduction::Mean),
        grid: Some(channels),
        ..Default::default()
    };
    let maps = Section {
        identifier: format!("{TEMPLATE}.maps"),
        cards: vec![surface.into(), peaks.into(), latest.into(), peak.into(), grid.into()],
        ..Section::new("Contour, Heat Strip and Grid")
    };

    // Histogram and Box Plot: Bins and Series Splits
    let voltages = Histogram {
        label: "Voltage Distribution".into(),
        identifier: format!("{TEMPLATE}.voltage_distribution"),
        description: "How often each instantaneous AC voltage occurred.".into(),
        y: vec![Trace::from(Measurement::voltage_v())],
        ..Default::default()
    };
    let currents = Histogram {
        label: "RMS Current by Phase".into(),
        identifier: format!("{TEMPLATE}.current_distribution"),
        description: "How often each RMS current occurred, split by charging phase in 40 bins.".into(),
        y: vec![Trace::from(Measurement::current_rms_a())],
        series_by: Some(Measurement::phase().into()),
        bins: Some(40),
        ..Default::default()
    };
    let spread = BoxPlot {
        label: "Voltage by Phase".into(),
        identifier: format!("{TEMPLATE}.voltage_by_phase"),
        description: "Spread of the instantaneous AC voltage in each charging phase.".into(),
        y: vec![Trace::from(Measurement::voltage_v())],
        series_by: Some(Measurement::phase().into()),
        ..Default::default()
    };
    let outputs = BoxPlot {
        label: "Power Spread".into(),
        identifier: format!("{TEMPLATE}.power_spread"),
        description: "Spread of AC input power next to apparent power.".into(),
        y: vec![Trace::from(Measurement::input_power_w()), Trace::from(apparent_power.clone())],
        unit: "W".into(),
        ..Default::default()
    };
    let distributions = Section {
        identifier: format!("{TEMPLATE}.distributions"),
        cards: vec![voltages.into(), currents.into(), spread.into(), outputs.into()],
        ..Section::new("Histogram and Box Plot")
    };

    // Bar and Pie: Aggregates, Arrangements, Pareto Order and Donut Holes
    let means = Bar {
        label: "Mean Signal by Phase".into(),
        identifier: format!("{TEMPLATE}.mean_signal_by_phase"),
        description: "Mean instantaneous and RMS voltage in each charging phase, side by side.".into(),
        x: Some(Measurement::phase().into()),
        y: vec![Trace::from(Measurement::voltage_v().mean()), Trace::from(Measurement::voltage_rms_v().mean())],
        arrangement: Some(BarArrangement::Grouped),
        ..Default::default()
    };
    let statistics = Bar {
        label: "RMS Voltage Statistics by Phase".into(),
        identifier: format!("{TEMPLATE}.voltage_statistics"),
        description: "Minimum, median, 95th percentile and maximum RMS voltage in each charging phase.".into(),
        x: Some(Measurement::phase().into()),
        y: vec![
            Trace::from(Measurement::voltage_rms_v().min()),
            Trace::from(Measurement::voltage_rms_v().median()),
            Trace::from(Measurement::voltage_rms_v().percentile(95.0)),
            Trace::from(Measurement::voltage_rms_v().max()),
        ],
        ..Default::default()
    };
    let energy = Bar {
        label: "Power Share by Phase".into(),
        identifier: format!("{TEMPLATE}.power_share"),
        description: "Summed input and apparent power in each charging phase, stacked.".into(),
        x: Some(Measurement::phase().into()),
        y: vec![Trace::from(Measurement::input_power_w().sum()), Trace::from(apparent_power.clone().sum())],
        unit: "W".into(),
        arrangement: Some(BarArrangement::Stacked),
        ..Default::default()
    };
    let totals = Bar {
        label: "Phase Sample Totals".into(),
        identifier: format!("{TEMPLATE}.phase_totals"),
        description: "Samples captured in each charging phase, largest first.".into(),
        x: Some(Measurement::phase().into()),
        y: vec![Trace::from(Measurement::sample_index().count())],
        unit: "samples".into(),
        pareto: true,
        ..Default::default()
    };
    let spread_by_phase = Bar {
        label: "Current Spread by Phase".into(),
        identifier: format!("{TEMPLATE}.current_spread"),
        description: "Standard deviation and RMS of the AC current in each charging phase.".into(),
        x: Some(Measurement::phase().into()),
        y: vec![Trace::from(Measurement::current_a().std()), Trace::from(Measurement::current_a().rms())],
        ..Default::default()
    };
    let share = Pie {
        label: "Samples by Phase".into(),
        identifier: format!("{TEMPLATE}.phase_share"),
        description: "Share of samples captured in each charging phase.".into(),
        x: Some(Measurement::phase().into()),
        y: vec![Trace::from(Measurement::sample_index().count())],
        unit: "samples".into(),
        hole: Some(0.5),
        ..Default::default()
    };
    let power = Pie {
        label: "Input Energy by Phase".into(),
        identifier: format!("{TEMPLATE}.energy_share"),
        description: "Share of summed AC input power drawn in each charging phase.".into(),
        x: Some(Measurement::phase().into()),
        y: vec![Trace::from(Measurement::input_power_w().sum())],
        ..Default::default()
    };
    let breakdown = Section {
        identifier: format!("{TEMPLATE}.breakdown"),
        cards: vec![means.into(), statistics.into(), energy.into(), totals.into(), spread_by_phase.into(), share.into(), power.into()],
        ..Section::new("Bar and Pie")
    };

    let records = Records {
        identifier: format!("{TEMPLATE}.records"),
        ..Default::default()
    };
    let evidence = Section {
        identifier: format!("{TEMPLATE}.evidence"),
        cards: vec![records.into()],
        ..Section::new("Evidence")
    };

    let signals = (0..100).map(|index| {
        TimeSeries {
            label: format!("Signal {}", index + 1),
            identifier: format!("{TEMPLATE}.signal_{index}"),
            description: "One of one hundred identical voltage plots that load the renderer.".into(),
            y: vec![Trace::from(Measurement::voltage_v())],
            ..Default::default()
        }
        .into()
    });
    let load = Section {
        identifier: format!("{TEMPLATE}.load"),
        cards: signals.collect(),
        collapsed: true,
        ..Section::new("Plot Load")
    };
    Document {
        identifier: format!("{TEMPLATE}.report"),
        sections: vec![time_series, frequency, relations, maps, distributions, breakdown, charging(TEMPLATE), evidence, load],
        ..Document::new("Plot Bench")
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
