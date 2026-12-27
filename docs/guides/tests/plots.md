# Plots

A plot names the fields it draws. It is live during the run and stays interactive in the report.

![Four plots from one run: a charge curve on two axes, a cell temperature heat strip, an efficiency map and a spectrum](../../screenshots/plots-light.png)

The examples use this stream:

```python
from dokime_sdk.templates import Field, Stream


class Rail(Stream):
    voltage: Field[float] = Field("Output Voltage", unit="V")
    current: Field[float] = Field("Load Current", unit="A")
```

## Over Time

```python
from dokime_sdk.templates import TimeSeries

rail = TimeSeries("Rail", y=[Rail.voltage])
```

Labels and units come from the fields. Leave out the plot's own label to use the field's.

## A Second Axis

Wrap a field in a `Trace` to say how it is drawn:

```python
from dokime_sdk.templates import Trace, TraceAxis

current = Trace(Rail.current, axis=TraceAxis.RIGHT)
rail = TimeSeries("Rail", y=[Rail.voltage, current])
```

## Limits

```python
from dokime_sdk.templates import ReferenceBand, ReferenceLine

nominal = ReferenceLine(12.0, label="Nominal")
allowed = ReferenceBand(center=12.0, tolerance=0.12, label="Allowed")
rail = TimeSeries("Rail", y=[Rail.voltage], reference_lines=[nominal], reference_bands=[allowed])
```

A band also takes `min` and `max`. The lines only show the limit. A [criterion](criteria.md) judges it.

## Something Against Something Else

```python
from dokime_sdk.templates import Xy

regulation = Xy("Load Regulation", x=Rail.current, y=[Rail.voltage])
```

## Calculate

Combine fields with arithmetic, and summarize them with `min()`, `max()`, `mean()`, `rms()`, `percentile(95)` and others:

```python
power = (Rail.voltage * Rail.current).label("Output Power")
ripple = (Rail.voltage - Rail.voltage.mean()).label("Ripple")

plots = [TimeSeries("Power", y=[power], unit="W"), TimeSeries("Ripple", y=[ripple])]
```

## Keep Some Rows

Comparing a field makes a filter:

```python
loaded = TimeSeries("Under Load", y=[Rail.voltage], filters=[Rail.current > 1.0])
```

## Mark Events

`markers` draws a line wherever a record was written:

```python
from dokime_sdk.templates import Record


class Trip(Record):
    reason: Field[str] = Field("Reason")


rail = TimeSeries("Rail", y=[Rail.voltage], markers=[Trip])
```

`Rail.voltage.at(Trip)` is the voltage held at each trip, for a table tile or an `Xy` plot over records.

## Choose a Kind

| To show | Use |
| --- | --- |
| Values over time | `TimeSeries` |
| One value against another | `Xy`, or `Trajectory` to follow the order in time |
| Frequencies in a signal | `FrequencySeries` |
| A value over two others | `Contour` |
| Many cells at a glance | `HeatStrip`, or `GridChart` for a fixed layout |
| Categories | `Bar`, `Pie` |
| How values spread | `Histogram`, `BoxPlot` |

[Plot Kinds](../../reference/plots.md) lists every option.
Put plots on a page with a [document](documents.md).
