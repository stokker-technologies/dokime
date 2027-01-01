# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Expressions Over Stream and Record Fields, and the Filters Their Comparisons Build"""

# === Imports === #

# Standard Library Imports
from datetime import timedelta
from enum import IntEnum
from typing import TYPE_CHECKING, Any, ClassVar, NoReturn, TypeVar, cast

# Third Party Imports
# Local Imports
from ._generated.proto.model.v1.expressions_pb2 import Aggregate as AggregateMessage
from ._generated.proto.model.v1.expressions_pb2 import ArithmeticOperator as ArithmeticOperatorMessage
from ._generated.proto.model.v1.expressions_pb2 import AtExpression, DataExpression, DocumentFilter, FieldReference, TransformExpression
from ._generated.proto.model.v1.expressions_pb2 import FilterOperator as FilterOperatorMessage
from ._values import Scalar, encode, seconds

# Type Checking Imports
if TYPE_CHECKING:
    from ._rows import Record

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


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


class Filter:
    """Keeps the Rows a Comparison Holds for; Write One by Comparing an Expression, as in `LinkChange.event == "connected"`."""

    def __init__(self, message: DocumentFilter) -> None:
        self.message = message

    def __bool__(self) -> NoReturn:
        raise TypeError("Compare Expression: A Comparison Is a Filter, Not True or False; Pass It in a Plot's filters")

    def __eq__(self, other: object) -> bool:
        return isinstance(other, Filter) and self.message == other.message

    __hash__ = None  # type: ignore[assignment]

    def __repr__(self) -> str:
        operator = _OPERATORS[self.message.operator]
        value = "" if operator == "exists" else f" {describe_scalar(self.message)}"
        return f"Filter({describe(self.message.expression)} {operator}{value})"


class Expression:
    """A Value Read From Each Row, or Computed From Several; Comparing It Builds a Filter."""

    # Comparisons Build Filters, So an Expression Has No Equality a Set or Dictionary Could Use.
    __hash__ = None  # type: ignore[assignment]

    def __init__(self, value: DataExpression, *, title: str = "") -> None:
        if not isinstance(value, DataExpression):
            raise TypeError("Expected a DataExpression")
        self.message = value
        # The Declared Field Label, Which Names a Plot That States None; the Host Reads Labels From the Frozen Declaration.
        self._title = title

    def __repr__(self) -> str:
        return f"Expression({describe(self.message)})"

    def label(self, label: str) -> "Expression":
        value = DataExpression()
        value.CopyFrom(self.message)
        value.label = label
        return Expression(value, title=label)

    # Arithmetic Combines Row by Row; an Aggregate Operand Is One Value Over the Whole Run (`v - v.median()`).
    def __add__(self, other: "Expression | float") -> "Expression":
        return self._arithmetic(other, ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_ADD)

    def __radd__(self, other: float) -> "Expression":
        return self._arithmetic(other, ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_ADD, reflected=True)

    def __sub__(self, other: "Expression | float") -> "Expression":
        return self._arithmetic(other, ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_SUBTRACT)

    def __rsub__(self, other: float) -> "Expression":
        return self._arithmetic(other, ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_SUBTRACT, reflected=True)

    def __mul__(self, other: "Expression | float") -> "Expression":
        return self._arithmetic(other, ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_MULTIPLY)

    def __rmul__(self, other: float) -> "Expression":
        return self._arithmetic(other, ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_MULTIPLY, reflected=True)

    def __truediv__(self, other: "Expression | float") -> "Expression":
        return self._arithmetic(other, ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_DIVIDE)

    def __rtruediv__(self, other: float) -> "Expression":
        return self._arithmetic(other, ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_DIVIDE, reflected=True)

    # A Comparison Keeps the Rows It Holds For; `==` Answers a Filter, Never a Boolean.
    def __eq__(self, other: Scalar) -> Filter:  # type: ignore[override]  # ty: ignore[incompatible-method-override]
        return self._filter(FilterOperatorMessage.FILTER_OPERATOR_EQ, other)

    def __ne__(self, other: Scalar) -> Filter:  # type: ignore[override]  # ty: ignore[incompatible-method-override]
        return self._filter(FilterOperatorMessage.FILTER_OPERATOR_NE, other)

    def __gt__(self, other: Scalar) -> Filter:
        return self._filter(FilterOperatorMessage.FILTER_OPERATOR_GT, other)

    def __ge__(self, other: Scalar) -> Filter:
        return self._filter(FilterOperatorMessage.FILTER_OPERATOR_GE, other)

    def __lt__(self, other: Scalar) -> Filter:
        return self._filter(FilterOperatorMessage.FILTER_OPERATOR_LT, other)

    def __le__(self, other: Scalar) -> Filter:
        return self._filter(FilterOperatorMessage.FILTER_OPERATOR_LE, other)

    def contains(self, text: str) -> Filter:
        return self._filter(FilterOperatorMessage.FILTER_OPERATOR_CONTAINS, text)

    def exists(self) -> Filter:
        return self._filter(FilterOperatorMessage.FILTER_OPERATOR_EXISTS, None)

    def at(self, record: "type[Record] | str", *, within: float | timedelta | None = None) -> "Expression":
        """The Value Held When Each Record Was Written; `within` Drops One Older Than That, in Seconds or a timedelta."""
        value = AtExpression(record_type=record if isinstance(record, str) else record.identifier)
        if within is not None:
            value.within_s = seconds(within)
        return self._transform(TransformExpression(at=value))

    def per_case(self) -> "Expression":
        return self._transform(TransformExpression(per_case=True))

    def aggregate(self, kind: Aggregate, *, percentile: float = 0.0) -> "Expression":
        if type(kind) is not Aggregate:
            raise TypeError("expected Aggregate, not text or an integer")
        value = DataExpression(label=self.message.label)
        value.aggregate.input.CopyFrom(self.message)
        value.aggregate.kind = cast(AggregateMessage, int(kind))
        value.aggregate.percentile = percentile
        return Expression(value, title=self._title)

    def percentile(self, rank: float) -> "Expression":
        return self.aggregate(Aggregate.PERCENTILE, percentile=rank)

    def count(self) -> "Expression":
        return self.aggregate(Aggregate.COUNT)

    def sum(self) -> "Expression":
        return self.aggregate(Aggregate.SUM)

    def min(self) -> "Expression":
        return self.aggregate(Aggregate.MIN)

    def max(self) -> "Expression":
        return self.aggregate(Aggregate.MAX)

    def mean(self) -> "Expression":
        return self.aggregate(Aggregate.MEAN)

    def std(self) -> "Expression":
        return self.aggregate(Aggregate.STDDEV)

    def median(self) -> "Expression":
        return self.aggregate(Aggregate.MEDIAN)

    def rms(self) -> "Expression":
        return self.aggregate(Aggregate.RMS)

    def first(self) -> "Expression":
        return self.aggregate(Aggregate.FIRST)

    def last(self) -> "Expression":
        return self.aggregate(Aggregate.LAST)

    def _arithmetic(self, other: "Expression | float", operator: ArithmeticOperatorMessage, *, reflected: bool = False) -> "Expression":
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
        return Expression(value, title=self.message.label)

    def _filter(self, operator: FilterOperatorMessage, value: Scalar) -> Filter:
        if isinstance(value, Expression):
            raise TypeError("Compare Expression: Compare It With a Value, Not Another Expression")
        return Filter(DocumentFilter(expression=self.message, operator=operator, value=encode(value)))

    def _transform(self, transform: TransformExpression) -> "Expression":
        value = DataExpression(label=self.message.label)
        value.transform.CopyFrom(transform)
        value.transform.input.CopyFrom(self.message)
        return Expression(value, title=self._title)


class FieldExpression[T](Expression):
    """One Declared Field, as `Rail.voltage` Reads It; T Is the Type of Its Values. Anything Computed From It Is an Expression."""

    __type_params__: ClassVar[tuple[TypeVar, ...]]


# === Public Functions === #


def field(stream: str, name: str) -> FieldExpression[Any]:
    """A Field of a Stream Named at Run Time; Read a Declared Stream's Field From Its Class, as in `Rail.voltage`."""
    return FieldExpression(DataExpression(stream=FieldReference(identifier=stream, field=name)))


def reference(value: Expression) -> FieldReference:
    """The Plain Field an Expression Reads."""
    kind = value.message.WhichOneof("kind") if isinstance(value, Expression) else None
    if kind == "stream":
        return value.message.stream
    if kind == "record":
        return value.message.record
    raise TypeError("Read Field: Pass a Field as Declared, Such as Rail.voltage")


def describe(value: DataExpression) -> str:
    """An Expression as Its Author Would Write It."""
    kind = value.WhichOneof("kind")
    if kind in ("stream", "record"):
        selected = value.stream if kind == "stream" else value.record
        return f"{selected.identifier}.{selected.field}"
    if kind == "parameter":
        return value.parameter
    if kind == "aggregate":
        name = AggregateMessage.Name(value.aggregate.kind).removeprefix("AGGREGATE_").lower()
        rank = f"{value.aggregate.percentile:g}" if name == "percentile" else ""
        return f"{describe(value.aggregate.input)}.{name}({rank})"
    if kind == "arithmetic":
        symbol = _ARITHMETIC[value.arithmetic.operator]
        return f"({describe(value.arithmetic.left)} {symbol} {describe(value.arithmetic.right)})"
    if kind == "transform":
        inner = describe(value.transform.input)
        transform = value.transform.WhichOneof("kind")
        if transform == "at":
            return f"{inner}.at({value.transform.at.record_type})"
        return f"{inner}.{transform}()"
    if kind == "literal":
        return f"{value.literal.number:g}"
    return "?"


def describe_scalar(value: DocumentFilter) -> str:
    kind = value.value.WhichOneof("kind")
    return repr(getattr(value.value, kind)) if kind else "None"


# === Private Functions === #

_OPERATORS = {
    FilterOperatorMessage.FILTER_OPERATOR_EQ: "==",
    FilterOperatorMessage.FILTER_OPERATOR_NE: "!=",
    FilterOperatorMessage.FILTER_OPERATOR_GT: ">",
    FilterOperatorMessage.FILTER_OPERATOR_GE: ">=",
    FilterOperatorMessage.FILTER_OPERATOR_LT: "<",
    FilterOperatorMessage.FILTER_OPERATOR_LE: "<=",
    FilterOperatorMessage.FILTER_OPERATOR_CONTAINS: "contains",
    FilterOperatorMessage.FILTER_OPERATOR_EXISTS: "exists",
}
_ARITHMETIC = {
    ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_ADD: "+",
    ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_SUBTRACT: "-",
    ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_MULTIPLY: "*",
    ArithmeticOperatorMessage.ARITHMETIC_OPERATOR_DIVIDE: "/",
}

# === Entry Point === #
