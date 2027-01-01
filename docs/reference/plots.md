# Plot Kinds

Every plot kind with its options. For a walk through the common ones, read [Plots](../guides/tests/plots.md). All names import
from `dokime_sdk.templates`.

## Options Every Kind Has

| Option | |
| --- | --- |
| `label` | Title. Without one, the first field's label |
| `y` | What to draw: fields, expressions or `Trace` values |
| `filters` | Conditions a row must meet, such as `Rail.current > 1.0` |
| `unit` | Replaces the field's unit |
| `description` | A line under the title |
| `columns`, `rows` | Size in the section, out of 12 columns |
| `identifier` | A stable name, when two plots would share one |

## Kinds

| Kind | Draws | Its own options |
| --- | --- | --- |
| `TimeSeries` | Values over time | `series_by`, `style`, `y_scale`, `display_points`, `markers`, references |
| `Xy` | One value against another | `x`, `series_by`, `style`, `x_scale`, `y_scale`, `interval`, `display_points`, references |
| `Trajectory` | One value against another, joined in time order | `x`, `series_by`, `style`, `x_scale`, `y_scale`, `display_points`, references |
| `FrequencySeries` | The spectrum of a signal | `style`, `x_scale`, `y_scale`, `sample_rate_hz`, `input_samples`, references |
| `Contour` | A value over two others, as `Trace(y, z=value)` | `x`, `reduction`, `render`, references |
| `HeatStrip` | One value per cell over time | `cells`, `facet`, `reduction` |
| `GridChart` | One value per cell of a fixed layout, frame by frame | `grid`, `reduction` |
| `Bar` | A bar per category | `x`, `series_by`, `arrangement`, `pareto` |
| `Pie` | A slice per category | `x`, `hole` |
| `Histogram` | How values are distributed | `series_by`, `bins` |
| `BoxPlot` | Median, quartiles and extremes | `series_by` |

"References" are `reference_lines` and `reference_bands`.

## What the Options Mean

| Option | |
| --- | --- |
| `x` | The field on the horizontal axis, or the categories of a `Bar` or `Pie` |
| `series_by` | One line, box or color per distinct value of a field |
| `style` | `PlotStyle.LINE`, `POINTS`, `LINE_POINTS` or `STEP` |
| `x_scale`, `y_scale` | `AxisScale.LINEAR` or `LOG` |
| `display_points` | How many points to draw at most |
| `markers` | Records drawn as vertical lines |
| `interval` | `XyInterval.SIGMA` shades one standard deviation around the mean |
| `sample_rate_hz` | Sample rate of the signal |
| `input_samples` | How many samples go into the spectrum |
| `reduction` | How several values in one cell become one: `Reduction.MEAN`, `MIN`, `MAX`, `LAST` or `COUNT` |
| `render` | `ContourRender.CELLS` or `BANDS` |
| `cells`, `facet` | The field that names a cell, and the one that groups cells |
| `arrangement` | `BarArrangement.GROUPED` or `STACKED` |
| `pareto` | `True` sorts the bars and adds the running share |
| `hole` | Size of a pie's hole, as a share of its radius |
| `bins` | Number of bins |

## Trace

`Trace(y, z=, color=, color_scale=, axis=)` says how one value is drawn.

| Option | |
| --- | --- |
| `z` | The value of a `Contour` |
| `color` | Colors each point by another field |
| `color_scale` | `ColorScale.THERMAL`, `VIRIDIS`, `CIVIDIS` or `INFERNO` |
| `axis` | `TraceAxis.LEFT` or `RIGHT` |

## References

| Value | |
| --- | --- |
| `ReferenceLine(value, label=, color=)` | A horizontal line |
| `ReferenceBand(min=, max=, label=, color=)` | A shaded range |
| `ReferenceBand(center=, tolerance=, label=, color=)` | A shaded range around a center |

Each value is a number or an expression, such as `Rail.voltage.median()` or `SupplyParameters.nominal`. An optional parameter left
empty draws nothing. In a cycle document, each distinct value is drawn once, and its label names the runs it belongs to.

## Grid

```python
from dokime_sdk.templates import Field, Grid, GridAxisEntry, GridChart, Stream


class Pad(Stream):
    row: Field[str] = Field("Row")
    column: Field[str] = Field("Column")
    frame: Field[int] = Field("Frame")
    pressure: Field[float] = Field("Pressure", unit="kPa")


layout = Grid(
    row=Pad.row,
    column=Pad.column,
    frame=Pad.frame,
    rows=[GridAxisEntry("a", "Front"), GridAxisEntry("b", "Back")],
    columns=[GridAxisEntry("l", "Left"), GridAxisEntry("r", "Right")],
)
pressure = GridChart("Pressure", y=[Pad.pressure], grid=layout)
```

`GridAxisEntry` also takes `order` and `group`. `highlights=[GridHighlight(row=, column=, label=)]` marks a cell.

## Expressions

| | |
| --- | --- |
| Parameters | `SupplyParameters.nominal`: the value the run's case gives a parameter |
| Arithmetic | `+` `-` `*` `/` between fields, parameters, numbers and summaries |
| Summaries | `count()` `sum()` `min()` `max()` `mean()` `median()` `std()` `rms()` `first()` `last()` `percentile(rank)` |
| Conditions | `==` `!=` `<` `<=` `>` `>=` `.contains(text)` `.exists()` |
| At an event | `.at(Trip, within=0.5)`: the value held when each `Trip` was written, at most half a second old |
| Time between events | `Ended.time_since(Began)`: the seconds from the latest `Began` record to each `Ended` |
| Title | `.label("Output Power")` |
| Several runs | `.per_case()` keeps the runs of a cycle document apart by case |
| Another plugin's data | `field("bench.rail", "voltage")` |

A summary covers the whole run: `Rail.voltage - Rail.voltage.mean()` subtracts one number from every sample.
