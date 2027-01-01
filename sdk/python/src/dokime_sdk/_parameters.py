# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Typed Template Parameter Declarations and Their Case Values."""

# === Imports === #

# Standard Library Imports
import inspect
import math
from collections.abc import Mapping, Sequence
from types import MappingProxyType, NoneType
from typing import Any, ClassVar, Self, TypeVar, cast, dataclass_transform, get_args, get_origin, get_type_hints, overload

# Third Party Imports
import harmos.plugin

# Local Imports
from ._expressions import Expression
from ._generated.proto.model.v1.expressions_pb2 import DataExpression
from ._generated.proto.model.v1.parameters_pb2 import Parameter as ParameterMessage
from ._generated.proto.model.v1.parameters_pb2 import ParameterExpression
from ._generated.proto.model.v1.scalar_pb2 import (
    VALUE_TYPE_BOOLEAN,
    VALUE_TYPE_FILE,
    VALUE_TYPE_INTEGER,
    VALUE_TYPE_LIST,
    VALUE_TYPE_NUMBER,
    VALUE_TYPE_TEXT,
    VALUE_TYPE_UNSIGNED_INTEGER,
    Value,
    ValueType,
)
from ._values import File, Scalar, encode

# Type Checking Imports

# === Public Exports === #

# === Constants === #

_REQUIRED: Any = object()

# === Types === #

UInt64 = harmos.plugin.UInt64
"""A Whole Number From 0 to 2**64 - 1."""
_SCALAR_KINDS: dict[object, tuple[type, ValueType]] = {
    bool: (bool, VALUE_TYPE_BOOLEAN),
    int: (int, VALUE_TYPE_INTEGER),
    UInt64: (int, VALUE_TYPE_UNSIGNED_INTEGER),
    float: (float, VALUE_TYPE_NUMBER),
    str: (str, VALUE_TYPE_TEXT),
}

# === Classes === #


class Parameter[T]:
    """One Parameter of a Template: Its Annotation States the Type, `| None` Makes It Optional.

    An instance holds the value; the class names it in documents, as in `ReferenceLine(SweepParameters.nominal)`.

    `sweep` runs one case per value when cases are created without parameters. The host checks limits and choices.
    """

    __type_params__: ClassVar[tuple[TypeVar, ...]]

    def __init__(
        self,
        label: str,
        *,
        unit: str = "",
        default: T = _REQUIRED,
        sweep: Sequence[T] = (),
        choices: Sequence[T] = (),
        min: float | None = None,
        max: float | None = None,
        min_items: int | None = None,
        max_items: int | None = None,
        media_types: Sequence[str] = (),
    ) -> None:
        if not isinstance(label, str) or not label.strip():
            raise ValueError("Declare Parameter: Give It a Label")
        where = f"Declare Parameter {label}"
        if any(bound is not None and not math.isfinite(bound) for bound in (min, max)):
            raise ValueError(f"{where}: Supply Finite Bounds")
        if min is not None and max is not None and min > max:
            raise ValueError(f"{where}: Set min No Greater Than max")
        if any(bound is not None and bound < 0 for bound in (min_items, max_items)):
            raise ValueError(f"{where}: Supply Nonnegative Item Bounds")
        if min_items is not None and max_items is not None and min_items > max_items:
            raise ValueError(f"{where}: Set min_items No Greater Than max_items")
        if default is not _REQUIRED and sweep:
            raise ValueError(f"{where}: State a default or a sweep, Not Both")
        self.label = label
        self.unit = unit
        self.default = default
        self.sweep = tuple(sweep)
        self.choices = tuple(choices)
        self.min, self.max = min, max
        self.min_items, self.max_items = min_items, max_items
        self.media_types = tuple(media_types)
        self.name = ""
        self._kind: object = None
        self._element: object = None
        self._required = True

    def __set_name__(self, owner: type, name: str) -> None:
        self.name = name

    @overload
    def __get__(self, instance: None, owner: type) -> Expression: ...

    @overload
    def __get__(self, instance: object, owner: type) -> T: ...

    def __get__(self, instance: object | None, owner: type) -> Expression | T:
        if instance is None:
            return cast(type[Fields], owner)._expression(self)
        values = cast(Fields, instance)._values
        if self.name in values:
            return cast(T, values[self.name])
        return cast(T, None) if self.default is _REQUIRED else self.default

    def __set__(self, instance: object, value: T) -> None:
        raise AttributeError(f"Set {type(instance).__name__}.{self.name}: Build a New {type(instance).__name__}; Its Values Never Change")

    def _bind(self, annotation: object, where: str) -> None:
        """Takes the Type From the Annotation, Then Checks the Values Stated Beside It."""
        members = get_args(annotation)
        if NoneType in members and get_origin(annotation) is not list:
            self._required = False
            (annotation,) = (member for member in members if member is not NoneType)
        listed = get_origin(annotation) is list
        self._kind, self._element = (list, get_args(annotation)[0]) if listed else (annotation, None)
        if (self._element if listed else self._kind) not in (_SCALAR_KINDS if listed else {**_SCALAR_KINDS, File: None}):
            raise TypeError(f"{where}: Annotate {self.name} With bool, int, UInt64, float, str, File or a List of One of the First Five")
        given = (*(() if self.default is _REQUIRED else (self.default,)), *self.sweep, *self.choices)
        for value in given:
            self._checked(value, where)
        if self.choices and self.default is not _REQUIRED and self.default is not None and self.default not in self.choices:
            raise ValueError(f"{where}: Choose the Default of {self.name} From Its Choices")
        if self.default is not _REQUIRED:
            self.default = cast(T, self._checked(self.default, where))

    def _checked(self, value: object, where: str) -> Scalar:
        """The Value in This Parameter's Type; a Whole Number Is a Valid `float`, Nothing Else Converts."""
        if value is None and not self._required:
            return None
        if self._kind is File and isinstance(value, File):
            return value
        if self._kind is list and isinstance(value, (list, tuple)):
            return [self._scalar(self._element, item, where) for item in value]
        if self._kind in _SCALAR_KINDS:
            return self._scalar(self._kind, value, where)
        raise self._mistyped(value, where)

    def _scalar(self, kind: object, value: object, where: str) -> Scalar:
        expected, _ = _SCALAR_KINDS[kind]
        if expected is float and type(value) is int:
            return float(value)
        if type(value) is not expected or kind == UInt64 and not 0 <= cast(int, value) < 2**64:
            raise self._mistyped(value, where)
        if expected is float and not math.isfinite(cast(float, value)):
            raise ValueError(f"{where}: Give {self.name} a Finite Number, Not {value}")
        return cast(Scalar, value)

    def _mistyped(self, value: object, where: str) -> TypeError:
        kind = f"list of {_name(self._element)}" if self._kind is list else _name(self._kind)
        return TypeError(f"{where}: Give {self.name} a Value of Type {kind}, Not {value!r}")

    def _encoded(self, value: Scalar) -> Value:
        if self._kind == UInt64 and value is not None:
            return Value(unsigned_integer=cast(int, value))
        return encode(value)

    def _definition(self) -> ParameterMessage:
        kinds: dict[object, ValueType] = {list: VALUE_TYPE_LIST, File: VALUE_TYPE_FILE}
        message = ParameterMessage(
            metadata={"identifier": self.name, "label": self.label},
            type=kinds[self._kind] if self._kind in kinds else _SCALAR_KINDS[self._kind][1],
            required=self._required,
            unit=self.unit,
            min=self.min,
            max=self.max,
            choices=[self._encoded(self._checked(value, self.label)) for value in self.choices],
            min_items=self.min_items,
            max_items=self.max_items,
            media_types=self.media_types,
        )
        if self._element is not None:
            message.element_type = _SCALAR_KINDS[self._element][1]
        if self.sweep:
            values = [ParameterExpression(literal=self._encoded(self._checked(value, self.label))) for value in self.sweep]
            message.expression.array.values.extend(values)
            message.expansion.cartesian = True
        # A Declared Asset Gets Its Digest When the Plugin Registers It.
        elif self.default is not _REQUIRED and self.default is not None and not isinstance(self.default, File):
            message.expression.literal.CopyFrom(self._encoded(cast(Scalar, self.default)))
        return message


class Fields:
    """Named Values a Class Declares With Parameter: a Template's Parameters or a Prompt's Fields."""

    _parameters: ClassVar[Mapping[str, Parameter[Any]]] = MappingProxyType({})
    _what: ClassVar[str] = ""
    _taken: ClassVar[frozenset[str]] = frozenset()

    def __init_subclass__(cls, *, what: str = "") -> None:
        super().__init_subclass__()
        if what:
            cls._what, cls._taken = what, frozenset(dir(cls))
            return
        where = f"Declare {cls._what} {cls.__name__}"
        own = {name: value for name, value in vars(cls).items() if isinstance(value, Parameter)}
        for name in inspect.get_annotations(cls):
            if name not in own:
                raise TypeError(f'{where}: Write {name} as {name}: Parameter[...] = Parameter("Label")')
        hints = get_type_hints(cls, include_extras=True) if own else {}
        for name, value in own.items():
            if name.startswith("_") or name in cls._taken:
                raise ValueError(f"{where}: Rename the Parameter {name}; the Class Uses That Name")
            if get_origin(hints.get(name)) is not Parameter:
                raise TypeError(f'{where}: Annotate {name} With Its Type, as in {name}: Parameter[float] = Parameter("{value.label}")')
            value._bind(get_args(hints[name])[0], where)
        cls._parameters = MappingProxyType({**cls._parameters, **own})

    def __init__(self, **values: Any) -> None:  # noqa: ANN401  # Type checkers read each parameter's own type.
        where = f"Build {type(self).__name__}"
        unknown = [name for name in values if name not in self._parameters]
        if unknown:
            raise TypeError(f"{where}: Remove {', '.join(unknown)}; Its Parameters Are {', '.join(self._parameters) or 'None'}")
        checked = {name: self._parameters[name]._checked(value, where) for name, value in values.items()}
        object.__setattr__(self, "_values", checked)

    _values: Mapping[str, Scalar]

    def __eq__(self, other: object) -> bool:
        return type(self) is type(other) and all(getattr(self, name) == getattr(other, name) for name in self._parameters)

    __hash__ = None  # type: ignore[assignment]

    def __repr__(self) -> str:
        return f"{type(self).__name__}({', '.join(f'{name}={getattr(self, name)!r}' for name in self._parameters)})"

    @classmethod
    def _holding(cls, values: Mapping[str, Scalar]) -> Self:
        """The Values the Host Resolved."""
        self = object.__new__(cls)
        object.__setattr__(self, "_values", dict(values))
        return self

    @classmethod
    def _expression(cls, parameter: Parameter[Any]) -> Expression:
        raise AttributeError(f"Read {cls.__name__}.{parameter.name}: Record What Was Submitted and Read the Record's Field")

    def _stated(self) -> dict[str, Value]:
        return {name: self._parameters[name]._encoded(value) for name, value in self._values.items()}


@dataclass_transform(kw_only_default=True, frozen_default=True, field_specifiers=(Parameter,))
class Parameters(Fields, what="Parameters"):
    """A Template's Parameters, Declared Once: One Value Is One Case, as in `SweepParameters(loads=[0.0, 1.0], nominal=12.0)`."""

    __dataclass_transform__: ClassVar[dict[str, object]]

    def __init__(self, **values: Any) -> None:  # noqa: ANN401  # Type checkers read each parameter's own type.
        # Only Stated Values Travel; the Host Fills the Rest From the Registered Template.
        super().__init__(**values)
        missing = [name for name, item in self._parameters.items() if name not in values and item.default is _REQUIRED]
        if missing:
            raise TypeError(f"Build {type(self).__name__}: Give a Value for {', '.join(missing)}")

    @classmethod
    def _expression(cls, parameter: Parameter[Any]) -> Expression:
        return Expression(DataExpression(parameter=parameter.name), title=parameter.label)


# === Public Functions === #


def declared(template: type) -> type[Parameters] | None:
    """The Parameters Class a Template's Body Annotates, as in `parameters: SweepParameters`."""
    where = f"Declare Template {template.__name__}"
    for owner in template.__mro__:
        if "parameters" in vars(owner):
            value = vars(owner)["parameters"]
            name = value.__name__ if isinstance(value, type) else "SweepParameters"
            raise TypeError(f"{where}: Write parameters: {name} as an Annotation Instead of Assigning It")
        found = inspect.get_annotations(owner).get("parameters")
        if isinstance(found, str):
            try:
                found = get_type_hints(owner)["parameters"]
            except NameError as error:
                raise TypeError(f"{where}: Import or Define {found} Before the Class, So parameters Resolves") from error
        if found is not None:
            if not (isinstance(found, type) and issubclass(found, Parameters)):
                raise TypeError(f"{where}: Annotate parameters With a Parameters Class")
            return found
    return None


# === Private Functions === #


def _name(kind: object) -> str:
    return "UInt64" if kind == UInt64 else str(getattr(kind, "__name__", kind))


# === Entry Point === #
