# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Streams and Records Declared as Classes Whose Fields Are Both Expressions and Values"""

# === Imports === #

# Standard Library Imports
import re
from collections.abc import Mapping, Sequence
from types import MappingProxyType
from typing import Any, ClassVar, Self, cast, dataclass_transform, get_args, get_origin, get_type_hints, overload

# Third Party Imports
from google.protobuf.message import Message
from harmos._columns import columns_type
from harmos.plugin import decode, encode, message_class
from pydantic import ConfigDict, create_model
from pydantic.fields import FieldInfo

# Local Imports
from ._expressions import Expression, FieldExpression
from ._generated.proto.model.v1.expressions_pb2 import DataExpression, FieldReference, TransformExpression
from ._generated.proto.model.v1.record_contracts_pb2 import FieldContract
from ._names import build_identifier, build_label
from ._payloads import Model

# Type Checking Imports

# === Public Exports === #

# === Constants === #

_REQUIRED: Any = object()

# === Types === #

# A Stream's Samples: Its Rows, or One Array per Field.
type Samples = Sequence[Stream] | Mapping[str, Sequence[Any]]

# === Classes === #


class Field[T]:
    """One Field of a Stream or Record: `Rail.voltage` Is Its Expression, `rail.voltage` Its Value.

    Plots, tiles, tables and reports read the label and unit declared here.
    """

    def __init__(self, label: str, *, unit: str = "", default: T = _REQUIRED) -> None:
        if not isinstance(label, str) or not label.strip():
            raise ValueError("Declare Field: Give It a Label")
        self.label = label
        self.unit = unit
        self.default = default
        self.name = ""

    def __set_name__(self, owner: type, name: str) -> None:
        self.name = name

    @overload
    def __get__(self, instance: None, owner: type) -> FieldExpression[T]: ...

    @overload
    def __get__(self, instance: object, owner: type) -> T: ...

    def __get__(self, instance: object | None, owner: type) -> FieldExpression[T] | T:
        if instance is not None:
            return cast(T, getattr(cast(_Row, instance)._values, self.name))
        return cast(type[_Row], owner)._expression(self)

    def __set__(self, instance: object, value: T) -> None:
        raise AttributeError(f"Set {type(instance).__name__}.{self.name}: Build a New {type(instance).__name__}; Its Values Never Change")


@dataclass_transform(kw_only_default=True, frozen_default=True, field_specifiers=(Field,))
class _Row:
    """Fields Declared Once: the Class Names Them in Expressions, an Instance Holds One Row's Values."""

    identifier: ClassVar[str] = ""
    label: ClassVar[str] = ""
    _kind: ClassVar[str] = ""
    _package: ClassVar[str] = Model.__harmos_package__
    _fields: ClassVar[Mapping[str, Field[Any]]] = MappingProxyType({})
    _model: ClassVar[type[Model]]
    _origin: ClassVar["type[_Row]"]

    def __init_subclass__(cls, *, package: str | None = None) -> None:
        super().__init_subclass__()
        if package is not None:
            cls._package = package
        if not cls._kind:
            return
        where = f"Declare {cls._kind} {cls.__name__}"
        if "identifier" not in vars(cls):
            cls.identifier = build_identifier(cls.__name__)
        if "label" not in vars(cls):
            cls.label = build_label(cls.__name__)
        if not isinstance(cls.label, str) or not cls.label.strip():
            raise ValueError(f"{where}: Give It a Label")
        build_identifier(cls.__name__, cls.identifier)
        declared = {name: value for name, value in vars(cls).items() if isinstance(value, Field)}
        for name in cls.__annotations__:
            if name not in declared and name not in _Row.__annotations__:
                raise TypeError(f'{where}: Write {name} as {name}: Field[...] = Field("Label")')
        if not declared:
            # A Class That Adds No Field Shares Its Parent's Rows, as Each Class named() Returns Does.
            return
        hints = get_type_hints(cls, include_extras=True)
        columns: dict[str, Any] = {}
        for name, value in declared.items():
            if name.startswith("_") or hasattr(_Row, name) or name in _RESERVED:
                raise ValueError(f"{where}: Rename the Field {name}; the Class Uses That Name")
            hint = hints.get(name)
            if get_origin(hint) is not Field:
                raise TypeError(f'{where}: Annotate {name} With Its Type, as in {name}: Field[float] = Field("{value.label}")')
            columns[name] = (get_args(hint)[0], ... if value.default is _REQUIRED else FieldInfo(default=value.default))
        inherited = getattr(cls, "_model", None)
        # The Identifier Names the Row's Message, So Two Classes May Share a Name Once Their Identifiers Differ.
        message = "".join(part[:1].upper() + part[1:] for part in re.split(r"[._]", cls.identifier))
        cls._fields = MappingProxyType({**cls._fields, **declared})
        cls._model = create_model(  # type: ignore[call-overload]
            message,
            __base__=inherited or _Values,
            __module__=cls.__module__,
            __cls_kwargs__={"package": cls._package},
            **columns,
        )

    def __init__(self, **values: Any) -> None:  # noqa: ANN401  # Type checkers read each field's own type.
        if not self._fields:
            raise TypeError(f"Build {type(self).__name__}: Declare Its Fields First")
        # Construction Is Strict, So Text Never Becomes a Number; Decoding Restores Enums From Their Wire Values.
        object.__setattr__(self, "_values", self._model.model_validate(values, strict=True))

    _values: Model

    def __eq__(self, other: object) -> bool:
        return type(self) is type(other) and self._values == other._values

    def __hash__(self) -> int:
        return hash((type(self), *(getattr(self._values, name) for name in self._fields)))

    def __repr__(self) -> str:
        return f"{type(self).__name__}({', '.join(f'{name}={getattr(self._values, name)!r}' for name in self._fields)})"

    def __replace__(self, **changes: Any) -> Self:  # noqa: ANN401  # Type checkers read each field's own type.
        return type(self)(**{name: getattr(self._values, name) for name in self._fields} | changes)

    @classmethod
    def named(cls, label: str, *, identifier: str) -> type[Self]:
        """The Same Fields Under Another Name, for Each of Several Alike: `[Rail.named(f"Channel {n}", identifier=f"channel_{n}") ...]`.

        Build Its Rows From the Class This Returns; the Same Arguments Return the Same Class.
        """
        named = _NAMED.get((cls, label, identifier))
        if named is None:
            named = type(cls.__name__, (cls,), {"label": label, "identifier": identifier, "__module__": cls.__module__})
            named._origin = cls
            _NAMED[cls, label, identifier] = named
        return cast(type[Self], named)

    def __reduce__(self) -> tuple[object, ...]:
        cls = type(self)
        origin = vars(cls).get("_origin")
        values = {name: getattr(self._values, name) for name in self._fields}
        return _rebuild, (cls, None, values) if origin is None else (origin, (cls.label, cls.identifier), values)

    @classmethod
    def _instead_of(cls, value: object) -> str:
        """Names the Expected Row and the One Received; Classes From named() Share a Name, So Identifiers Tell Them Apart."""
        if not isinstance(value, _Row):
            return f"{cls.__name__}, Not {type(value).__name__}"
        other = type(value)
        return (
            f'{cls.__name__} of {cls._kind} "{cls.label}" ({cls.identifier}), Not of "{other.label}" ({other.identifier}); '
            "Build the Row From the Class the Declaration Lists"
        )

    @classmethod
    def _expression[T](cls, field: Field[T]) -> FieldExpression[T]:
        selected = FieldReference(identifier=cls.identifier, field=field.name)
        return FieldExpression(DataExpression(**{cls._kind.lower(): selected}), title=field.label)  # type: ignore[arg-type]  # ty: ignore[invalid-argument-type]

    @classmethod
    def _message(cls) -> type[Message]:
        if not cls._fields:
            raise TypeError(f"Declare {cls._kind} {cls.__name__}: Give It at Least One Field")
        return message_class(cls._model)

    @classmethod
    def _contracts(cls) -> list[FieldContract]:
        return [FieldContract(identifier=name, label=field.label, unit=field.unit) for name, field in cls._fields.items()]

    @classmethod
    def _decode(cls, message: Message) -> Self:
        cls._message()
        return cls._holding(decode(cls._model, message))

    @classmethod
    def _holding(cls, values: Model) -> Self:
        row = object.__new__(cls)
        object.__setattr__(row, "_values", values)
        return row

    def _encode(self) -> Message:
        return encode(self._values)


class Stream(_Row):
    """A Stream Declared by Its Class: `class Rail(Stream)` With One `Field` per Sampled Value."""

    _kind = "Stream"

    @classmethod
    def _count(cls, samples: object) -> int:
        """How Many Samples a List of Rows, or One Array per Field, Holds."""
        where = f"Sample {cls.__name__}"
        if isinstance(samples, Mapping):
            if set(samples) != set(cls._fields):
                raise ValueError(f"{where}: Give One Array for Each of {', '.join(cls._fields)}")
            counts = {name: len(samples[name]) for name in cls._fields}
            if len(set(counts.values())) > 1:
                held = ", ".join(f"{name} Has {count}" for name, count in counts.items())
                raise ValueError(f"{where}: Give Every Field as Many Values: {held}")
            return next(iter(counts.values()))
        if isinstance(samples, Sequence) and all(type(row) is cls for row in samples):
            return len(samples)
        stray = next((row for row in samples if type(row) is not cls), None) if isinstance(samples, Sequence) else None
        if isinstance(stray, _Row):
            raise TypeError(f"{where}: Give Rows of {cls._instead_of(stray)}")
        raise TypeError(f"{where}: Give a List of {cls.__name__} Rows, or a Dictionary With One Array per Field")

    @classmethod
    def _slice(cls, samples: Samples, first: int, count: int) -> Samples:
        """Some of the Samples `_count` Counted, in the Same Form."""
        if isinstance(samples, Mapping):
            return {name: values[first : first + count] for name, values in samples.items()}
        return samples[first : first + count]

    @classmethod
    def _columns(cls, stream: str, samples: Samples) -> Message:
        """The Samples `_count` Counted as the Columns Message the Host Reads."""
        kind = columns_type(cls._message(), stream)
        if isinstance(samples, Mapping):
            columns = samples
        else:
            rows = [row._encode() for row in samples]
            optional = {name for name in cls._fields if cls._message().DESCRIPTOR.fields_by_name[name].containing_oneof is not None}
            columns = {
                name: [None if name in optional and not row.HasField(name) else getattr(row, name) for row in rows] for name in cls._fields
            }
        result = kind()
        for name, values in columns.items():
            column = getattr(result, name)
            optional = kind.DESCRIPTOR.nested_types_by_name.get(f"Field{kind.DESCRIPTOR.fields_by_name[name].number}")
            if optional is None:
                column.extend(values)
            else:
                for value in values:
                    column.add(**({} if value is None else {"value": value}))
        return result


class Record(_Row):
    """A Record Declared by Its Class: `class LoadPoint(Record)` With One `Field` per Value It Keeps."""

    _kind = "Record"

    @classmethod
    def time_since(cls, other: "type[Record] | str") -> Expression:
        """The Time From the Latest `other` Record to Each of These, in Seconds."""
        value = DataExpression()
        value.transform.CopyFrom(TransformExpression(time_between=other if isinstance(other, str) else other.identifier))
        value.transform.input.record.identifier = cls.identifier
        return Expression(value, title=cls.label)


class _Values(Model):
    """The Validated Values of One Row; Their Model Carries the Row's Protobuf Shape."""

    model_config = ConfigDict(extra="forbid", frozen=True)


# === Public Functions === #

# === Private Functions === #

_NAMED: dict[tuple[type[_Row], str, str], type[_Row]] = {}


def _rebuild(declared: type[_Row], named: tuple[str, str] | None, values: dict[str, Any]) -> _Row:
    """Unpickles a Row; One of a named() Class Names That Class Again."""
    return (declared if named is None else declared.named(named[0], identifier=named[1]))(**values)


_RESERVED = frozenset({"time_since"})

# === Entry Point === #
