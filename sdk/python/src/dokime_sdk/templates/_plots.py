# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Plot and Trace Values Over Canonical Model Messages."""

# === Imports === #

# Standard Library Imports
from collections.abc import Iterable
from dataclasses import KW_ONLY, dataclass, field, fields
from enum import IntEnum
from typing import ClassVar, cast

# Third Party Imports
# Local Imports
from .._expressions import Expression, Filter
from .._generated.proto.model.v1.documents_pb2 import Card
from .._generated.proto.model.v1.expressions_pb2 import DataExpression
from .._generated.proto.model.v1.plots_pb2 import AxisScale as AxisScaleMessage
from .._generated.proto.model.v1.plots_pb2 import BarArrangement as BarArrangementMessage
from .._generated.proto.model.v1.plots_pb2 import ColorScale as ColorScaleMessage
from .._generated.proto.model.v1.plots_pb2 import ContourRender as ContourRenderMessage
from .._generated.proto.model.v1.plots_pb2 import GridAxisEntry as GridAxisEntryMessage
from .._generated.proto.model.v1.plots_pb2 import GridChart as GridChartMessage
from .._generated.proto.model.v1.plots_pb2 import GridHighlight as GridHighlightMessage
from .._generated.proto.model.v1.plots_pb2 import Plot as PlotMessage
from .._generated.proto.model.v1.plots_pb2 import PlotKind
from .._generated.proto.model.v1.plots_pb2 import PlotStyle as PlotStyleMessage
from .._generated.proto.model.v1.plots_pb2 import Reduction as ReductionMessage
from .._generated.proto.model.v1.plots_pb2 import ReferenceBand as ReferenceBandMessage
from .._generated.proto.model.v1.plots_pb2 import ReferenceLine as ReferenceLineMessage
from .._generated.proto.model.v1.plots_pb2 import Trace as TraceMessage
from .._generated.proto.model.v1.plots_pb2 import TraceAxis as TraceAxisMessage
from .._generated.proto.model.v1.plots_pb2 import XyInterval as XyIntervalMessage
from .._rows import Record
from ._parts import _Card, _Part, metadata

# Type Checking Imports

# === Public Exports === #


# === Constants === #

# === Types === #

# === Classes === #


class Reduction(IntEnum):
    MEAN = ReductionMessage.Value("REDUCTION_MEAN")
    MIN = ReductionMessage.Value("REDUCTION_MIN")
    MAX = ReductionMessage.Value("REDUCTION_MAX")
    LAST = ReductionMessage.Value("REDUCTION_LAST")
    COUNT = ReductionMessage.Value("REDUCTION_COUNT")


class ContourRender(IntEnum):
    CELLS = ContourRenderMessage.Value("CONTOUR_RENDER_CELLS")
    BANDS = ContourRenderMessage.Value("CONTOUR_RENDER_BANDS")


class BarArrangement(IntEnum):
    GROUPED = BarArrangementMessage.Value("BAR_ARRANGEMENT_GROUPED")
    STACKED = BarArrangementMessage.Value("BAR_ARRANGEMENT_STACKED")


class XyInterval(IntEnum):
    SIGMA = XyIntervalMessage.Value("XY_INTERVAL_SIGMA")


class PlotStyle(IntEnum):
    LINE = PlotStyleMessage.Value("PLOT_STYLE_LINE")
    POINTS = PlotStyleMessage.Value("PLOT_STYLE_POINTS")
    LINE_POINTS = PlotStyleMessage.Value("PLOT_STYLE_LINE_POINTS")
    STEP = PlotStyleMessage.Value("PLOT_STYLE_STEP")


class AxisScale(IntEnum):
    LINEAR = AxisScaleMessage.Value("AXIS_SCALE_LINEAR")
    LOG = AxisScaleMessage.Value("AXIS_SCALE_LOG")


class ColorScale(IntEnum):
    THERMAL = ColorScaleMessage.Value("COLOR_SCALE_THERMAL")
    VIRIDIS = ColorScaleMessage.Value("COLOR_SCALE_VIRIDIS")
    CIVIDIS = ColorScaleMessage.Value("COLOR_SCALE_CIVIDIS")
    INFERNO = ColorScaleMessage.Value("COLOR_SCALE_INFERNO")


class TraceAxis(IntEnum):
    LEFT = TraceAxisMessage.Value("TRACE_AXIS_LEFT")
    RIGHT = TraceAxisMessage.Value("TRACE_AXIS_RIGHT")


@dataclass(frozen=True, eq=False, repr=False)
class Trace(_Part):
    """One Plotted Value: Its Own Y, Optional Z and Colour, Drawn Against the Plot's Axes."""

    y: Expression | None = None
    _: KW_ONLY
    z: Expression | None = None
    color: Expression | None = None
    color_scale: ColorScale = ColorScale.THERMAL
    axis: TraceAxis = TraceAxis.LEFT
    message: TraceMessage = field(init=False)

    def __post_init__(self) -> None:
        message = TraceMessage(axis=cast(TraceAxisMessage, _enum(self.axis, TraceAxis)))
        for name in ("y", "z", "color"):
            value = getattr(self, name)
            if value is not None:
                getattr(message, name).CopyFrom(_expression(value))
        if self.color is not None:
            message.color_scale = cast(ColorScaleMessage, _enum(self.color_scale, ColorScale))
        self._hold(message=message)


@dataclass(frozen=True, eq=False, repr=False)
class GridAxisEntry(_Part):
    """One Row or Column of a Grid Chart: Its Key, Label, Order and Optional Group."""

    key: str
    label: str = ""
    _: KW_ONLY
    order: int = 0
    group: str | None = None
    message: GridAxisEntryMessage = field(init=False)

    def __post_init__(self) -> None:
        self._hold(message=GridAxisEntryMessage(key=self.key, label=self.label, order=self.order, group=self.group))


@dataclass(frozen=True, eq=False, repr=False)
class GridHighlight(_Part):
    """Marks the Grid Cell Where Row and Column Meet."""

    _: KW_ONLY
    row: Expression
    column: Expression
    label: str = ""
    message: GridHighlightMessage = field(init=False)

    def __post_init__(self) -> None:
        self._hold(message=GridHighlightMessage(row=_expression(self.row), column=_expression(self.column), label=self.label))


@dataclass(frozen=True, eq=False, repr=False)
class ReferenceLine(_Part):
    """A Horizontal Line at a Constant or an Expression's Value."""

    value: Expression | float
    _: KW_ONLY
    label: str = ""
    color: str = ""
    message: ReferenceLineMessage = field(init=False)

    def __post_init__(self) -> None:
        self._hold(message=ReferenceLineMessage(value=_value(self.value), label=self.label, color=self.color))


@dataclass(frozen=True, eq=False, repr=False)
class ReferenceBand(_Part):
    """A Shaded Range Between Min and Max, or Around a Center Within a Tolerance."""

    _: KW_ONLY
    min: Expression | float | None = None
    max: Expression | float | None = None
    center: Expression | float | None = None
    tolerance: Expression | float | None = None
    label: str = ""
    color: str = ""
    message: ReferenceBandMessage = field(init=False)

    def __post_init__(self) -> None:
        message = ReferenceBandMessage(label=self.label, color=self.color)
        for name in ("min", "max", "center", "tolerance"):
            value = getattr(self, name)
            if value is not None:
                getattr(message, name).CopyFrom(_value(value))
        self._hold(message=message)


@dataclass(frozen=True, eq=False, repr=False)
class Grid(_Part):
    """A Grid Chart's Row, Column and Frame Bindings With Their Entries and Highlights."""

    _: KW_ONLY
    row: Expression
    column: Expression
    frame: Expression
    rows: Iterable[GridAxisEntry] = ()
    columns: Iterable[GridAxisEntry] = ()
    highlights: Iterable[GridHighlight] = ()
    summary_label: str = ""
    message: GridChartMessage = field(init=False)

    def __post_init__(self) -> None:
        self._hold(
            message=GridChartMessage(
                row=_expression(self.row),
                column=_expression(self.column),
                frame=_expression(self.frame),
                rows=[entry.message for entry in self._listed("rows", self.rows, GridAxisEntry)],
                columns=[entry.message for entry in self._listed("columns", self.columns, GridAxisEntry)],
                highlights=[item.message for item in self._listed("highlights", self.highlights, GridHighlight)],
                summary_label=self.summary_label,
            )
        )


@dataclass(frozen=True, eq=False, repr=False)
class Plot(_Card):
    """A Plot of One Kind: It Owns Its Axes, Scales and Window; y Lists the Plotted Values, Each an Expression or a Trace."""

    KIND: ClassVar[str] = "UNSPECIFIED"

    label: str | None = None
    _: KW_ONLY
    y: Expression | Trace | Iterable[Expression | Trace] = ()
    identifier: str | None = None
    description: str = ""
    unit: str = ""
    filters: Iterable[Filter] = ()
    message: PlotMessage = field(init=False)

    def __post_init__(self) -> None:
        if type(self) is Plot:
            raise TypeError("Choose a Plot Kind, Such as TimeSeries or Xy")
        message = PlotMessage(kind=cast(PlotKind, PlotKind.Value(f"PLOT_KIND_{self.KIND}")), unit=self.unit)
        plotted: Iterable[Expression | Trace] = [self.y] if isinstance(self.y, (Expression, Trace)) else self.y
        titles = []
        for item in self._listed("y", plotted, Expression, Trace):
            trace = Trace(item) if isinstance(item, Expression) else item
            if trace.z is not None and self.KIND != "CONTOUR":
                raise ValueError("Use Trace z Only in a Contour")
            message.traces.add().CopyFrom(trace.message)
            titled = trace.z if trace.z is not None else trace.y
            titles.append(titled._title if titled is not None else "")
        message.filters.extend(item.message for item in self._listed("filters", self.filters, Filter))
        shared = {option.name for option in fields(Plot)}
        for option in fields(self):
            if option.name not in shared:
                self._option(message, option.name)
        label = self.label
        if label is None:
            first = message.traces[0] if message.traces else None
            expression = (first.z if first.HasField("z") else first.y) if first is not None else message.x
            label = next(filter(None, titles), "") or _label(expression)
        message.metadata.CopyFrom(metadata(label, self.identifier))
        message.metadata.description = self.description
        self._hold(message=message)
        self._place(Card(metadata=message.metadata, plot=message))

    def _option(self, message: PlotMessage, name: str) -> None:
        """Writes One Option of This Kind Into Its Message."""
        value = getattr(self, name)
        if name in _LISTS:
            listed = self._listed(name, value, _LISTS[name])
            getattr(message, name).extend(item.message for item in listed)
        elif name == "markers":
            markers = self._listed(name, value, type, str)
            message.marker_records.extend(record if isinstance(record, str) else record.identifier for record in markers)
        elif value is None:
            return
        elif name in _EXPRESSIONS:
            getattr(message, _EXPRESSIONS[name]).CopyFrom(_expression(value))
        elif name in _CHOICES:
            setattr(message, name, _enum(value, _CHOICES[name]))
        elif name == "pareto":
            if type(value) is not bool:
                raise TypeError("pareto requires a Boolean")
            message.pareto = value
        elif name == "grid":
            if not isinstance(value, Grid):
                raise TypeError("Build GridChart: Pass a Grid Value in grid")
            message.grid.CopyFrom(value.message)
        else:
            setattr(message, _NUMBERS[name], value)


@dataclass(frozen=True, eq=False, repr=False)
class TimeSeries(Plot):
    """A Time Series of Each Trace; Markers Name Record Kinds Drawn Along Time."""

    KIND = "TIME_SERIES"

    _: KW_ONLY
    series_by: Expression | None = None
    style: PlotStyle | None = None
    y_scale: AxisScale | None = None
    display_points: int | None = None
    reference_lines: Iterable[ReferenceLine] = ()
    reference_bands: Iterable[ReferenceBand] = ()
    markers: Iterable[type[Record] | str] = ()


@dataclass(frozen=True, eq=False, repr=False)
class FrequencySeries(Plot):
    """The Spectrum of Each Trace."""

    KIND = "FREQUENCY_SERIES"

    _: KW_ONLY
    style: PlotStyle | None = None
    x_scale: AxisScale | None = None
    y_scale: AxisScale | None = None
    sample_rate_hz: float | None = None
    input_samples: int | None = None
    reference_lines: Iterable[ReferenceLine] = ()
    reference_bands: Iterable[ReferenceBand] = ()


@dataclass(frozen=True, eq=False, repr=False)
class Xy(Plot):
    """Each Trace Against x."""

    KIND = "XY"

    _: KW_ONLY
    x: Expression | None = None
    series_by: Expression | None = None
    style: PlotStyle | None = None
    x_scale: AxisScale | None = None
    y_scale: AxisScale | None = None
    interval: XyInterval | None = None
    display_points: int | None = None
    reference_lines: Iterable[ReferenceLine] = ()
    reference_bands: Iterable[ReferenceBand] = ()


@dataclass(frozen=True, eq=False, repr=False)
class Trajectory(Plot):
    """Each Trace Against x in Time Order."""

    KIND = "TRAJECTORY"

    _: KW_ONLY
    x: Expression | None = None
    series_by: Expression | None = None
    style: PlotStyle | None = None
    x_scale: AxisScale | None = None
    y_scale: AxisScale | None = None
    display_points: int | None = None
    reference_lines: Iterable[ReferenceLine] = ()
    reference_bands: Iterable[ReferenceBand] = ()


@dataclass(frozen=True, eq=False, repr=False)
class Contour(Plot):
    """Each Trace's z Over x and the Trace's y."""

    KIND = "CONTOUR"

    _: KW_ONLY
    x: Expression | None = None
    reduction: Reduction | None = None
    render: ContourRender | None = None
    reference_lines: Iterable[ReferenceLine] = ()
    reference_bands: Iterable[ReferenceBand] = ()


@dataclass(frozen=True, eq=False, repr=False)
class HeatStrip(Plot):
    """Each Cell's Last Value Unless Another Reduction Is Chosen."""

    KIND = "HEAT_STRIP"

    _: KW_ONLY
    cells: Expression | None = None
    facet: Expression | None = None
    reduction: Reduction = Reduction.LAST


@dataclass(frozen=True, eq=False, repr=False)
class GridChart(Plot):
    """Values Laid Out on a Grid of Rows and Columns."""

    KIND = "GRID_CHART"

    _: KW_ONLY
    grid: Grid | None = None
    reduction: Reduction | None = None


@dataclass(frozen=True, eq=False, repr=False)
class Bar(Plot):
    """A Bar per Category of x; y Aggregates Choose Each Bar's Height."""

    KIND = "BAR"

    _: KW_ONLY
    x: Expression | None = None
    series_by: Expression | None = None
    arrangement: BarArrangement | None = None
    pareto: bool = False


@dataclass(frozen=True, eq=False, repr=False)
class Pie(Plot):
    """A Slice per Category of x."""

    KIND = "PIE"

    _: KW_ONLY
    x: Expression | None = None
    hole: float | None = None


@dataclass(frozen=True, eq=False, repr=False)
class Histogram(Plot):
    """Bins Each Trace's y."""

    KIND = "HISTOGRAM"

    _: KW_ONLY
    series_by: Expression | None = None
    bins: int | None = None


@dataclass(frozen=True, eq=False, repr=False)
class BoxPlot(Plot):
    """The Spread of Each Trace's y."""

    KIND = "BOX_PLOT"

    _: KW_ONLY
    series_by: Expression | None = None


# === Public Functions === #

# === Private Functions === #

_EXPRESSIONS = {"x": "x", "series_by": "series_by", "cells": "cell", "facet": "facet"}
_LISTS: dict[str, type[_Part]] = {"reference_lines": ReferenceLine, "reference_bands": ReferenceBand}
_CHOICES: dict[str, type[IntEnum]] = {
    "style": PlotStyle,
    "x_scale": AxisScale,
    "y_scale": AxisScale,
    "reduction": Reduction,
    "render": ContourRender,
    "arrangement": BarArrangement,
    "interval": XyInterval,
}
_NUMBERS = {
    "hole": "hole",
    "sample_rate_hz": "sample_rate_hz",
    "input_samples": "input_samples",
    "bins": "histogram_bins",
    "display_points": "display_points",
}


def _expression(value: Expression) -> DataExpression:
    if not isinstance(value, Expression):
        raise TypeError("plot bindings require a field expression, not text")
    return value.message


def _value(value: Expression | float) -> DataExpression:
    if isinstance(value, Expression):
        return value.message
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        constant = DataExpression()
        constant.literal.number = float(value)
        return constant
    raise TypeError("expected an expression or a number")


def _label(value: DataExpression) -> str:
    """The Label of an Expression That Carries No Declared One."""
    if value.label:
        return value.label
    kind = value.WhichOneof("kind")
    if kind in ("stream", "record"):
        return getattr(value, kind).field
    if kind in ("aggregate", "transform"):
        return _label(getattr(value, kind).input)
    return "Value"


def _enum(value: IntEnum, expected: type[IntEnum]) -> int:
    if type(value) is not expected:
        if expected is ContourRender:
            raise TypeError("expected ContourRender.CELLS or ContourRender.BANDS")
        raise TypeError(f"expected {expected.__name__}, not text or an integer")
    return int(value)


# === Entry Point === #
