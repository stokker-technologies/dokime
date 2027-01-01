# Draw Plots

You name the fields to draw, and Dokime makes the plot. It updates while the test runs and stays interactive in the report.

![Four plots from one run: a charge curve on two axes, a cell temperature heat strip, an efficiency map and a spectrum](../../screenshots/plots-light.png)

The examples use the stream `Rail`, with `voltage` and `current`, from
[Measure With Streams and Records](measurements.md). To show a plot, put it in a section of the test's
[document](documents.md). They all start with these imports:

```rust
use dokime::documents::*;
use dokime::templates::*;
```

```python
from dokime_sdk.templates import ReferenceBand, ReferenceLine, TimeSeries, Trace, TraceAxis, Xy
```

```csharp
using Dokime.Documents;
using Dokime.Templates;
```

```cpp
#include <dokime/documents.hpp>
#include <dokime/plugin.hpp>

using namespace dokime::documents;
using namespace dokime::templates;
```

## Plot Values Over Time

```rust
let rail = TimeSeries { label: "Rail".into(), y: vec![Rail::voltage().into()], ..Default::default() };
```

```python
rail = TimeSeries("Rail", y=[Rail.voltage])
```

```csharp
var rail = new TimeSeries("Rail") { Y = [Rail.Field(row => row.Voltage)] };
```

```cpp
const TimeSeries rail{.label = "Rail", .y = {Rail::field(&Rail::voltage)}};
```

The axis label and the unit come from the field.

## Use a Second Axis

Volts and amperes rarely share a scale. Put one of them on the right:

```rust
let current = Trace { axis: TraceAxis::Right, ..Trace::from(Rail::current()) };
let rail = TimeSeries { label: "Rail".into(), y: vec![Rail::voltage().into(), current], ..Default::default() };
```

```python
current = Trace(Rail.current, axis=TraceAxis.RIGHT)
rail = TimeSeries("Rail", y=[Rail.voltage, current])
```

```csharp
var current = new Trace(Rail.Field(row => row.Current)) { Axis = TraceAxis.Right };
var rail = new TimeSeries("Rail") { Y = [Rail.Field(row => row.Voltage), current] };
```

```cpp
const Trace current{.y = Rail::field(&Rail::current), .axis = dokime::TRACE_AXIS_RIGHT};
const TimeSeries rail{.label = "Rail", .y = {Rail::field(&Rail::voltage), current}};
```

## Show the Limits

Add a line for one value, or a band for a range:

```rust
let nominal = ReferenceLine { value: Some(12.0.into()), label: "Nominal".into(), ..Default::default() };
let allowed = ReferenceBand {
    min: Some(11.88.into()),
    max: Some(12.12.into()),
    label: "Allowed".into(),
    ..Default::default()
};
let rail = TimeSeries {
    y: vec![Rail::voltage().into()],
    reference_lines: vec![nominal],
    reference_bands: vec![allowed],
    ..Default::default()
};
```

```python
nominal = ReferenceLine(12.0, label="Nominal")
allowed = ReferenceBand(min=11.88, max=12.12, label="Allowed")
rail = TimeSeries("Rail", y=[Rail.voltage], reference_lines=[nominal], reference_bands=[allowed])
```

```csharp
var nominal = new ReferenceLine(12.0) { Label = "Nominal" };
var allowed = new ReferenceBand { Min = 11.88, Max = 12.12, Label = "Allowed" };
var rail = new TimeSeries("Rail")
{
  Y = [Rail.Field(row => row.Voltage)],
  ReferenceLines = [nominal],
  ReferenceBands = [allowed],
};
```

```cpp
const ReferenceLine nominal{.value = 12.0, .label = "Nominal"};
const ReferenceBand allowed{.min = 11.88, .max = 12.12, .label = "Allowed"};
const TimeSeries rail{
    .label = "Rail", .y = {Rail::field(&Rail::voltage)}, .reference_lines = {nominal}, .reference_bands = {allowed}};
```

When the limits depend on the case, take them from the test's [parameters](parameters.md). Name a parameter on its class, as you
name a field on its stream:

```rust
#[derive(dokime::Parameters)]
struct SupplyParameters {
    #[dokime(label = "Nominal", unit = "V", sweep = [5.0, 12.0])]
    nominal: f64,
    #[dokime(label = "Tolerance", unit = "V", default = 0.1)]
    tolerance: f64,
}

fn allowed() -> ReferenceBand {
    ReferenceBand {
        center: Some(SupplyParameters::nominal()),
        tolerance: Some(SupplyParameters::tolerance()),
        label: "Allowed".into(),
        ..Default::default()
    }
}
```

```python
from dokime_sdk.templates import Parameter, Parameters


class SupplyParameters(Parameters):
    nominal: Parameter[float] = Parameter("Nominal", unit="V", sweep=[5.0, 12.0])
    tolerance: Parameter[float] = Parameter("Tolerance", unit="V", default=0.1)


allowed = ReferenceBand(center=SupplyParameters.nominal, tolerance=SupplyParameters.tolerance, label="Allowed")
```

```csharp
public sealed class SupplyParameters : Parameters
{
  [Parameter("Nominal", Unit = "V", Sweep = new[] { 5.0, 12.0 })]
  public double Nominal { get; init; }

  [Parameter("Tolerance", Unit = "V")]
  public double Tolerance { get; init; } = 0.1;

  public static readonly ReferenceBand Allowed = new()
  {
    Center = SupplyParameters.Field(row => row.Nominal),
    Tolerance = SupplyParameters.Field(row => row.Tolerance),
    Label = "Allowed",
  };
}
```

```cpp
struct SupplyParameters {
  double nominal = 5.0;
  double tolerance = 0.1;

  static std::vector<Parameter> definition() {
    return {Parameter::of<&SupplyParameters::nominal>("Nominal", {.unit = "V", .sweep = {5.0, 12.0}}),
            Parameter::of<&SupplyParameters::tolerance>("Tolerance", {.unit = "V"})};
  }
};

ReferenceBand allowed() {
  return {.center = parameter(&SupplyParameters::nominal),
          .tolerance = parameter(&SupplyParameters::tolerance),
          .label = "Allowed"};
}
```

Each run draws the limits of its own case. In a cycle document, runs with the same limits share one band, and runs with
different limits get one each, labelled with the run.

These lines are only drawn. To make a test fail at a limit, write a [criterion](criteria.md).

## Plot One Value Against Another

```rust
let regulation = Xy {
    label: "Load Regulation".into(),
    x: Some(Rail::current().into()),
    y: vec![Rail::voltage().into()],
    ..Default::default()
};
```

```python
regulation = Xy("Load Regulation", x=Rail.current, y=[Rail.voltage])
```

```csharp
var regulation = new Xy("Load Regulation") { X = Rail.Field(row => row.Current), Y = [Rail.Field(row => row.Voltage)] };
```

```cpp
const Xy regulation{.label = "Load Regulation", .x = Rail::field(&Rail::current), .y = {Rail::field(&Rail::voltage)}};
```

## Plot a Calculated Value

Fields can be added, subtracted, multiplied and divided. You don't have to sample the output power if you already have
voltage and current:

```rust
let power = (Rail::voltage() * Rail::current()).label("Output Power");
let plot = TimeSeries { label: "Power".into(), y: vec![power.into()], unit: "W".into(), ..Default::default() };
```

```python
power = (Rail.voltage * Rail.current).label("Output Power")
plot = TimeSeries("Power", y=[power], unit="W")
```

```csharp
var power = (Rail.Field(row => row.Voltage) * Rail.Field(row => row.Current)).Label("Output Power");
var plot = new TimeSeries("Power") { Y = [power], Unit = "W" };
```

```cpp
const auto power = (Rail::field(&Rail::voltage) * Rail::field(&Rail::current)).label("Output Power");
const TimeSeries plot{.label = "Power", .y = {power}, .unit = "W"};
```

Summaries such as the minimum, the mean or a percentile work too. They cover the whole run, so "voltage minus its mean"
shows the ripple.

## Leave Rows Out

A comparison with a field makes a filter. This plot keeps only the samples taken under load:

```rust
let loaded = TimeSeries {
    label: "Under Load".into(),
    y: vec![Rail::voltage().into()],
    filters: vec![Rail::current().gt(1.0)],
    ..Default::default()
};
```

```python
loaded = TimeSeries("Under Load", y=[Rail.voltage], filters=[Rail.current > 1.0])
```

```csharp
var loaded = new TimeSeries("Under Load")
{
  Y = [Rail.Field(row => row.Voltage)],
  Filters = [Rail.Field(row => row.Current) > 1.0],
};
```

```cpp
const TimeSeries loaded{
    .label = "Under Load", .y = {Rail::field(&Rail::voltage)}, .filters = {Rail::field(&Rail::current) > 1.0}};
```

## Mark Events

Draw a vertical line wherever a [record](measurements.md#write-a-record) was written, here at every load point:

```rust
let rail = TimeSeries {
    y: vec![Rail::voltage().into()],
    markers: vec![LoadPoint::record().into()],
    ..Default::default()
};
```

```python
rail = TimeSeries("Rail", y=[Rail.voltage], markers=[LoadPoint])
```

```csharp
var rail = new TimeSeries("Rail") { Y = [Rail.Field(row => row.Voltage)], Markers = [typeof(LoadPoint)] };
```

```cpp
const TimeSeries rail{.label = "Rail", .y = {Rail::field(&Rail::voltage)}, .markers = {LoadPoint::record()}};
```

## Choose a Plot

| You want to show | Use |
| --- | --- |
| Values over time | `TimeSeries` |
| One value against another | `Xy`, or `Trajectory` to connect the points in time order |
| The frequencies in a signal | `FrequencySeries` |
| A value that depends on two others, such as efficiency over voltage and load | `Contour` |
| Many cells or sensors at a glance | `HeatStrip`, or `GridChart` when they have a fixed layout |
| Categories, such as failures per cause | `Bar`, `Pie` |
| How much values spread | `Histogram`, `BoxPlot` |

[Plots](../../reference/plots.md) lists every option of each.
