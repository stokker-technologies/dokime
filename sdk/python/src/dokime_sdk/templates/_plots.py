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
from enum import IntEnum
from typing import ClassVar, Self, cast

# Third Party Imports
# Local Imports
from .._generated.proto.model.v1.expressions_pb2 import Aggregate as AggregateMessage
from .._generated.proto.model.v1.expressions_pb2 import ArithmeticOperator as ArithmeticOperatorMessage
from .._generated.proto.model.v1.expressions_pb2 import (
    AtExpression,
    DataExpression,
    DocumentFilter,
    FieldReference,
    TransformExpression,
)
from .._generated.proto.model.v1.expressions_pb2 import FilterOperator as FilterOperatorMessage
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
from .._values import Scalar, encode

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


class Aggregate(IntEnum):
    COUNT = AggregateMessage.Value("AGGREGATE_COUNT")
    SUM = AggregateMessage.Value("AGGREGATE_SUM")
    MIN = AggregateMessage.Value("AGGREGATE_MIN")
    MAX = AggregateMessage.Value("AGGREGATE_MAX")
    MEAN = AggregateMessage.Value("AGGREGATE_MEAN")
    STDDEV = AggregateMessage.Value("AGGREGATE_STDDEV")
    MEDIAN = AggregateMessage.Value("AGGREGATE_MEDIAN")
    PERCENTILE = AggregateMessage.Value("AGGREGATE_PERCENTILE")
    FIRST = AggregateMessage.Value("AGGREGATE_FIRST")
    LAST = AggregateMessage.Value("AGGREGATE_LAST")
    RMS = AggregateMessage.Value("AGGREGATE_RMS")


class FilterOperator(IntEnum):
    EQ = FilterOperatorMessage.Value("FILTER_OPERATOR_EQ")
    NE = FilterOperatorMessage.Value("FILTER_OPERATOR_NE")
    GT = FilterOperatorMessage.Value("FILTER_OPERATOR_GT")
    GE = FilterOperatorMessage.Value("FILTER_OPERATOR_GE")
    LT = FilterOperatorMessage.Value("FILTER_OPERATOR_LT")
    LE = FilterOperatorMessage.Value("FILTER_OPERATOR_LE")
    CONTAINS = FilterOperatorMessage.Value("FILTER_OPERATOR_CONTAINS")
    EXISTS = FilterOperatorMessage.Value("FILTER_OPERATOR_EXISTS")


class Expression:
    def __init__(self, value: DataExpression) -> None:
        if not isinstance(value, DataExpression):
            raise TypeError("Expected a DataExpression")
        self.message = value

    def label(self, label: str) -> Self:
        value = DataExpression()
        value.CopyFrom(self.message)
        value.label = label
        return type(self)(value)

    # Arithmetic Combines Row by Row; an Aggregate Operand Is One Value Over the Whole Run (`v - v.median()`).
    def __add__(self, other: "Expression | float") -> Self:
        return self._arithmetic(other, ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_ADD)

    def __radd__(self, other: float) -> Self:
        return self._arithmetic(other, ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_ADD, reflected=True)

    def __sub__(self, other: "Expression | float") -> Self:
        return self._arithmetic(other, ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_SUBTRACT)

    def __rsub__(self, other: float) -> Self:
        return self._arithmetic(other, ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_SUBTRACT, reflected=True)

    def __mul__(self, other: "Expression | float") -> Self:
        return self._arithmetic(other, ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_MULTIPLY)

    def __rmul__(self, other: float) -> Self:
        return self._arithmetic(other, ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_MULTIPLY, reflected=True)

    def __truediv__(self, other: "Expression | float") -> Self:
        return self._arithmetic(other, ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_DIVIDE)

    def __rtruediv__(self, other: float) -> Self:
        return self._arithmetic(other, ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_DIVIDE, reflected=True)

    def _arithmetic(self, other: "Expression | float", operator: ArithmeticOperatorMessage, *, reflected: bool = False) -> Self:
        if isinstance(other, Expression):
            operand = other.message
        elif isinstance(other, (int, float)) and not isinstance(other, bool):
            operand = DataExpression()
            operand.literal.number = float(other)
        else:
            raise TypeError("arithmetic combines an expression with an expression or a number")
        left, right = (operand, self.message) if reflected else (self.message, operand)
        value = DataExpression(label=self.message.label)
        value.arithmetic.left.CopyFrom(left)
        value.arithmetic.operator = operator
        value.arithmetic.right.CopyFrom(right)
        return type(self)(value)

    def detail(self, name: str) -> Self:
        return self._transform(TransformExpression(detail=name))

    def at(self, record_type: str) -> Self:
        return self._transform(TransformExpression(at=AtExpression(record_type=record_type)))

    def within_s(self, tolerance_s: float) -> Self:
        if self.message.WhichOneof("kind") != "transform" or self.message.transform.WhichOneof("kind") != "at":
            raise ValueError("Set Within Seconds: Apply at Before within_s")
        value = DataExpression()
        value.CopyFrom(self.message)
        value.transform.at.within_s = tolerance_s
        return type(self)(value)

    def per_case(self) -> Self:
        return self._transform(TransformExpression(per_case=True))

    def aggregate(self, kind: Aggregate, *, percentile: float = 0.0) -> Self:
        value = DataExpression(label=self.message.label)
        value.aggregate.input.CopyFrom(self.message)
        value.aggregate.kind = cast(AggregateMessage, _enum(kind, Aggregate))
        value.aggregate.percentile = percentile
        return type(self)(value)

    def percentile(self, rank: float) -> Self:
        return self.aggregate(Aggregate.PERCENTILE, percentile=rank)

    def _transform(self, transform: TransformExpression) -> Self:
        value = DataExpression(label=self.message.label)
        value.transform.CopyFrom(transform)
        value.transform.input.CopyFrom(self.message)
        return type(self)(value)

    def count(self) -> Self:
        return self.aggregate(Aggregate.COUNT)

    def sum(self) -> Self:
        return self.aggregate(Aggregate.SUM)

    def min(self) -> Self:
        return self.aggregate(Aggregate.MIN)

    def max(self) -> Self:
        return self.aggregate(Aggregate.MAX)

    def mean(self) -> Self:
        return self.aggregate(Aggregate.MEAN)

    def std(self) -> Self:
        return self.aggregate(Aggregate.STDDEV)

    def median(self) -> Self:
        return self.aggregate(Aggregate.MEDIAN)

    def rms(self) -> Self:
        return self.aggregate(Aggregate.RMS)

    def first(self) -> Self:
        return self.aggregate(Aggregate.FIRST)

    def last(self) -> Self:
        return self.aggregate(Aggregate.LAST)


class Trace:
    """One Plotted Value: Its Own Y, Optional Z and Colour, Drawn Against the Plot's Axes."""

    def __init__(
        self,
        y: Expression | None = None,
        *,
        z: Expression | None = None,
        color: Expression | None = None,
        color_scale: ColorScale | None = None,
        axis: TraceAxis = TraceAxis.LEFT,
    ) -> None:
        self.message = TraceMessage(axis=cast(TraceAxisMessage, _enum(axis, TraceAxis)))
        if y is not None:
            self.message.y.CopyFrom(_expression(y))
        if z is not None:
            self.message.z.CopyFrom(_expression(z))
        if color is not None:
            self.message.color.CopyFrom(_expression(color))
        if color_scale is not None:
            self.message.color_scale = cast(ColorScaleMessage, _enum(color_scale, ColorScale))


class Filter:
    """Keeps the Rows Whose Expression Satisfies the Operator Against the Value."""

    def __init__(self, expression: Expression, operator: FilterOperator, value: Scalar = None) -> None:
        self.message = DocumentFilter(
            expression=_expression(expression),
            operator=cast(FilterOperatorMessage, _enum(operator, FilterOperator)),
            value=encode(value),
        )


class GridAxisEntry:
    """One Row or Column of a Grid Chart: Its Key, Label, Order and Optional Group."""

    def __init__(self, key: str, label: str = "", *, order: int = 0, group: str | None = None) -> None:
        self.message = GridAxisEntryMessage(key=key, label=label, order=order, group=group)


class GridHighlight:
    """Marks the Grid Cell Where Row and Column Meet."""

    def __init__(self, *, row: Expression, column: Expression, label: str = "") -> None:
        self.message = GridHighlightMessage(row=_expression(row), column=_expression(column), label=label)


class ReferenceLine:
    """A Horizontal Line at a Constant or an Expression's Value."""

    def __init__(self, value: "Expression | float", *, label: str = "", color: str = "") -> None:
        self.message = ReferenceLineMessage(value=_value(value), label=label, color=color)


class ReferenceBand:
    """A Shaded Range Between Min and Max, or Around a Center Within a Tolerance."""

    def __init__(
        self,
        *,
        min: "Expression | float | None" = None,
        max: "Expression | float | None" = None,
        center: "Expression | float | None" = None,
        tolerance: "Expression | float | None" = None,
        label: str = "",
        color: str = "",
    ) -> None:
        self.message = ReferenceBandMessage(label=label, color=color)
        for name, value in (("min", min), ("max", max), ("center", center), ("tolerance", tolerance)):
            if value is not None:
                getattr(self.message, name).CopyFrom(_value(value))


class Grid:
    """A Grid Chart's Row, Column and Frame Bindings With Their Entries and Highlights."""

    def __init__(
        self,
        *,
        row: Expression,
        column: Expression,
        frame: Expression,
        rows: Iterable[GridAxisEntry] = (),
        columns: Iterable[GridAxisEntry] = (),
        highlights: Iterable[GridHighlight] = (),
        summary_label: str = "",
    ) -> None:
        self.message = GridChartMessage(
            row=_expression(row),
            column=_expression(column),
            frame=_expression(frame),
            rows=[_value_of(entry, GridAxisEntry).message for entry in rows],
            columns=[_value_of(entry, GridAxisEntry).message for entry in columns],
            highlights=[_value_of(highlight, GridHighlight).message for highlight in highlights],
            summary_label=summary_label,
        )


class Plot:
    """A Plot of One Kind: It Owns Its Axes, Scales and Window; y Lists the Plotted Values, Each an Expression or a Trace."""

    KIND: ClassVar[str] = "UNSPECIFIED"

    def __init__(
        self,
        label: str | None = None,
        *,
        y: "Expression | Trace | Iterable[Expression | Trace]" = (),
        id: str | None = None,
        description: str = "",
        unit: str = "",
        columns: int | None = None,
        rows: int | None = None,
        filters: Iterable[Filter] = (),
    ) -> None:
        if type(self) is Plot:
            raise TypeError("Choose a Plot Kind, Such as TimeSeries or Xy")
        message = PlotMessage(kind=cast(PlotKind, PlotKind.Value(f"PLOT_KIND_{self.KIND}")), unit=unit)
        for trace in [y] if isinstance(y, (Expression, Trace)) else y:
            if isinstance(trace, Expression):
                trace = Trace(trace)
            if not isinstance(trace, Trace):
                raise TypeError("Plot y requires expressions or Trace values")
            if self.KIND != "CONTOUR" and trace.message.HasField("z"):
                raise ValueError("Use Trace z Only in a Contour")
            message.traces.add().CopyFrom(trace.message)
        message.filters.extend(_value_of(item, Filter).message for item in filters)
        self.message = message
        self.columns = columns
        self.rows = rows
        self._label = label
        self._id = id
        self._description = description

    def _options(self, **options: object) -> None:
        """Writes This Kind's Options, Then Names the Plot."""
        from ._documents import expression_label, metadata

        message = self.message
        for name, value in options.items():
            if value is None or value == ():
                continue
            if name in _EXPRESSIONS:
                getattr(message, _EXPRESSIONS[name]).CopyFrom(_expression(cast(Expression, value)))
            elif name in _CHOICES:
                setattr(message, name, _enum(cast(IntEnum, value), _CHOICES[name]))
            elif name == "pareto":
                if type(value) is not bool:
                    raise TypeError("pareto requires a Boolean")
                message.pareto = value
            elif name == "grid":
                message.grid.CopyFrom(_value_of(value, Grid).message)
            elif name == "reference_lines":
                message.reference_lines.extend(_value_of(line, ReferenceLine).message for line in cast(Iterable[object], value))
            elif name == "reference_bands":
                message.reference_bands.extend(_value_of(band, ReferenceBand).message for band in cast(Iterable[object], value))
            elif name == "markers":
                message.marker_records.extend(cast(Iterable[str], value))
            else:
                setattr(message, _NUMBERS[name], value)
        label = self._label
        if label is None:
            first = message.traces[0] if message.traces else None
            expression = (first.z if first.HasField("z") else first.y) if first is not None else message.x
            label = expression_label(expression)
        message.metadata.CopyFrom(metadata(label))
        if self._id is not None:
            message.metadata.identifier = self._id
        message.metadata.description = self._description


class TimeSeries(Plot):
    """A Time Series of Each Trace; Markers Name Record Kinds Drawn Along Time."""

    KIND = "TIME_SERIES"

    def __init__(
        self,
        label: str | None = None,
        *,
        y: "Expression | Trace | Iterable[Expression | Trace]" = (),
        id: str | None = None,
        description: str = "",
        unit: str = "",
        columns: int | None = None,
        rows: int | None = None,
        filters: Iterable[Filter] = (),
        series_by: Expression | None = None,
        style: PlotStyle | None = None,
        y_scale: AxisScale | None = None,
        display_points: int | None = None,
        reference_lines: Iterable[ReferenceLine] = (),
        reference_bands: Iterable[ReferenceBand] = (),
        markers: Iterable[str] = (),
    ) -> None:
        super().__init__(label, y=y, id=id, description=description, unit=unit, columns=columns, rows=rows, filters=filters)
        self._options(
            series_by=series_by,
            style=style,
            y_scale=y_scale,
            display_points=display_points,
            reference_lines=reference_lines,
            reference_bands=reference_bands,
            markers=markers,
        )


class FrequencySeries(Plot):
    """The Spectrum of Each Trace."""

    KIND = "FREQUENCY_SERIES"

    def __init__(
        self,
        label: str | None = None,
        *,
        y: "Expression | Trace | Iterable[Expression | Trace]" = (),
        id: str | None = None,
        description: str = "",
        unit: str = "",
        columns: int | None = None,
        rows: int | None = None,
        filters: Iterable[Filter] = (),
        style: PlotStyle | None = None,
        x_scale: AxisScale | None = None,
        y_scale: AxisScale | None = None,
        sample_rate_hz: float | None = None,
        input_samples: int | None = None,
        reference_lines: Iterable[ReferenceLine] = (),
        reference_bands: Iterable[ReferenceBand] = (),
    ) -> None:
        super().__init__(label, y=y, id=id, description=description, unit=unit, columns=columns, rows=rows, filters=filters)
        self._options(
            style=style,
            x_scale=x_scale,
            y_scale=y_scale,
            sample_rate_hz=sample_rate_hz,
            input_samples=input_samples,
            reference_lines=reference_lines,
            reference_bands=reference_bands,
        )


class Xy(Plot):
    """Each Trace Against x."""

    KIND = "XY"

    def __init__(
        self,
        label: str | None = None,
        *,
        y: "Expression | Trace | Iterable[Expression | Trace]" = (),
        id: str | None = None,
        description: str = "",
        unit: str = "",
        columns: int | None = None,
        rows: int | None = None,
        filters: Iterable[Filter] = (),
        x: Expression | None = None,
        series_by: Expression | None = None,
        style: PlotStyle | None = None,
        x_scale: AxisScale | None = None,
        y_scale: AxisScale | None = None,
        interval: XyInterval | None = None,
        display_points: int | None = None,
        reference_lines: Iterable[ReferenceLine] = (),
        reference_bands: Iterable[ReferenceBand] = (),
    ) -> None:
        super().__init__(label, y=y, id=id, description=description, unit=unit, columns=columns, rows=rows, filters=filters)
        self._options(
            x=x,
            series_by=series_by,
            style=style,
            x_scale=x_scale,
            y_scale=y_scale,
            interval=interval,
            display_points=display_points,
            reference_lines=reference_lines,
            reference_bands=reference_bands,
        )


class Trajectory(Plot):
    """Each Trace Against x in Time Order."""

    KIND = "TRAJECTORY"

    def __init__(
        self,
        label: str | None = None,
        *,
        y: "Expression | Trace | Iterable[Expression | Trace]" = (),
        id: str | None = None,
        description: str = "",
        unit: str = "",
        columns: int | None = None,
        rows: int | None = None,
        filters: Iterable[Filter] = (),
        x: Expression | None = None,
        series_by: Expression | None = None,
        style: PlotStyle | None = None,
        x_scale: AxisScale | None = None,
        y_scale: AxisScale | None = None,
        display_points: int | None = None,
        reference_lines: Iterable[ReferenceLine] = (),
        reference_bands: Iterable[ReferenceBand] = (),
    ) -> None:
        super().__init__(label, y=y, id=id, description=description, unit=unit, columns=columns, rows=rows, filters=filters)
        self._options(
            x=x,
            series_by=series_by,
            style=style,
            x_scale=x_scale,
            y_scale=y_scale,
            display_points=display_points,
            reference_lines=reference_lines,
            reference_bands=reference_bands,
        )


class Contour(Plot):
    """Each Trace's z Over x and the Trace's y."""

    KIND = "CONTOUR"

    def __init__(
        self,
        label: str | None = None,
        *,
        y: "Expression | Trace | Iterable[Expression | Trace]" = (),
        id: str | None = None,
        description: str = "",
        unit: str = "",
        columns: int | None = None,
        rows: int | None = None,
        filters: Iterable[Filter] = (),
        x: Expression | None = None,
        reduction: Reduction | None = None,
        render: ContourRender | None = None,
        reference_lines: Iterable[ReferenceLine] = (),
        reference_bands: Iterable[ReferenceBand] = (),
    ) -> None:
        super().__init__(label, y=y, id=id, description=description, unit=unit, columns=columns, rows=rows, filters=filters)
        self._options(x=x, reduction=reduction, render=render, reference_lines=reference_lines, reference_bands=reference_bands)


class HeatStrip(Plot):
    """Each Cell's Last Value Unless Another Reduction Is Chosen."""

    KIND = "HEAT_STRIP"

    def __init__(
        self,
        label: str | None = None,
        *,
        y: "Expression | Trace | Iterable[Expression | Trace]" = (),
        id: str | None = None,
        description: str = "",
        unit: str = "",
        columns: int | None = None,
        rows: int | None = None,
        filters: Iterable[Filter] = (),
        cells: Expression | None = None,
        facet: Expression | None = None,
        reduction: Reduction = Reduction.LAST,
    ) -> None:
        super().__init__(label, y=y, id=id, description=description, unit=unit, columns=columns, rows=rows, filters=filters)
        self._options(cells=cells, facet=facet, reduction=reduction)


class GridChart(Plot):
    """Values Laid Out on a Grid of Rows and Columns."""

    KIND = "GRID_CHART"

    def __init__(
        self,
        label: str | None = None,
        *,
        y: "Expression | Trace | Iterable[Expression | Trace]" = (),
        id: str | None = None,
        description: str = "",
        unit: str = "",
        columns: int | None = None,
        rows: int | None = None,
        filters: Iterable[Filter] = (),
        grid: Grid | None = None,
        reduction: Reduction | None = None,
    ) -> None:
        super().__init__(label, y=y, id=id, description=description, unit=unit, columns=columns, rows=rows, filters=filters)
        self._options(grid=grid, reduction=reduction)


class Bar(Plot):
    """A Bar per Category of x; y Aggregates Choose Each Bar's Height."""

    KIND = "BAR"

    def __init__(
        self,
        label: str | None = None,
        *,
        y: "Expression | Trace | Iterable[Expression | Trace]" = (),
        id: str | None = None,
        description: str = "",
        unit: str = "",
        columns: int | None = None,
        rows: int | None = None,
        filters: Iterable[Filter] = (),
        x: Expression | None = None,
        series_by: Expression | None = None,
        arrangement: BarArrangement | None = None,
        pareto: bool = False,
    ) -> None:
        super().__init__(label, y=y, id=id, description=description, unit=unit, columns=columns, rows=rows, filters=filters)
        self._options(x=x, series_by=series_by, arrangement=arrangement, pareto=pareto)


class Pie(Plot):
    """A Slice per Category of x."""

    KIND = "PIE"

    def __init__(
        self,
        label: str | None = None,
        *,
        y: "Expression | Trace | Iterable[Expression | Trace]" = (),
        id: str | None = None,
        description: str = "",
        unit: str = "",
        columns: int | None = None,
        rows: int | None = None,
        filters: Iterable[Filter] = (),
        x: Expression | None = None,
        hole: float | None = None,
    ) -> None:
        super().__init__(label, y=y, id=id, description=description, unit=unit, columns=columns, rows=rows, filters=filters)
        self._options(x=x, hole=hole)


class Histogram(Plot):
    """Bins Each Trace's y."""

    KIND = "HISTOGRAM"

    def __init__(
        self,
        label: str | None = None,
        *,
        y: "Expression | Trace | Iterable[Expression | Trace]" = (),
        id: str | None = None,
        description: str = "",
        unit: str = "",
        columns: int | None = None,
        rows: int | None = None,
        filters: Iterable[Filter] = (),
        series_by: Expression | None = None,
        bins: int | None = None,
    ) -> None:
        super().__init__(label, y=y, id=id, description=description, unit=unit, columns=columns, rows=rows, filters=filters)
        self._options(series_by=series_by, bins=bins)


class BoxPlot(Plot):
    """The Spread of Each Trace's y."""

    KIND = "BOX_PLOT"

    def __init__(
        self,
        label: str | None = None,
        *,
        y: "Expression | Trace | Iterable[Expression | Trace]" = (),
        id: str | None = None,
        description: str = "",
        unit: str = "",
        columns: int | None = None,
        rows: int | None = None,
        filters: Iterable[Filter] = (),
        series_by: Expression | None = None,
    ) -> None:
        super().__init__(label, y=y, id=id, description=description, unit=unit, columns=columns, rows=rows, filters=filters)
        self._options(series_by=series_by)


# === Public Functions === #


def field(stream: str, name: str) -> Expression:
    return Expression(DataExpression(stream=FieldReference(identifier=stream, field=name)))


# === Private Functions === #

_EXPRESSIONS = {"x": "x", "series_by": "series_by", "cells": "cell", "facet": "facet"}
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


def _value(value: "Expression | float") -> DataExpression:
    if isinstance(value, Expression):
        return value.message
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        constant = DataExpression()
        constant.literal.number = float(value)
        return constant
    raise TypeError("expected an expression or a number")


def _value_of[T](value: object, expected: type[T]) -> T:
    if not isinstance(value, expected):
        raise TypeError(f"expected {expected.__name__}")
    return value


def _enum(value: IntEnum, expected: type[IntEnum]) -> int:
    if type(value) is not expected:
        if expected is ContourRender:
            raise TypeError("expected ContourRender.CELLS or ContourRender.BANDS")
        raise TypeError(f"expected {expected.__name__}, not text or an integer")
    return int(value)


# === Entry Point === #
