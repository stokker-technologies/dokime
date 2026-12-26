# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""What Every Document, Section, Card and Plot Value Shares."""

# === Imports === #

# Standard Library Imports
import re
from collections.abc import Iterable
from dataclasses import dataclass, field, fields

# Third Party Imports
from google.protobuf.message import Message

# Local Imports
from .._generated.proto.model.v1.documents_pb2 import Card, CardLayout
from .._generated.proto.model.v1.metadata_pb2 import Metadata

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


@dataclass(frozen=True, eq=False, repr=False)
class _Part:
    """A Frozen Value Checked When Written; Two Are Equal When They Say the Same."""

    def __eq__(self, other: object) -> bool:
        return self._said() == other._said() if isinstance(other, _Part) and type(self) is type(other) else NotImplemented

    __hash__ = None  # type: ignore[assignment]

    def __repr__(self) -> str:
        stated = []
        for item in sorted(fields(self), key=lambda item: bool(item.kw_only)):
            value = getattr(self, item.name) if item.init else None
            # An Expression's == Builds a Filter, So Only Plain Values Compare With Their Defaults.
            if not item.init or value is item.default or isinstance(value, (str, int, float, tuple)) and value == item.default:
                continue
            stated.append(f"{item.name}={value!r}" if item.kw_only else repr(value))
        return f"{type(self).__name__}({', '.join(stated)})"

    def _said(self) -> Message:
        message: Message = getattr(self, "message")
        return message

    def _hold(self, **values: object) -> None:
        for name, value in values.items():
            object.__setattr__(self, name, value)

    def _listed[T](self, name: str, items: Iterable[T], *kinds: type) -> tuple[T, ...]:
        """Keeps a Collection as a Tuple of the Values It Takes."""
        if isinstance(items, (_Part, str)) or not isinstance(items, Iterable):
            raise TypeError(f"Build {type(self).__name__}: Pass a List of {name.replace('_', ' ').title()}")
        values = tuple(items)
        for value in values:
            if not isinstance(value, kinds):
                expected = "Plot or Card" if kinds == (_Card,) else " or ".join(kind.__name__ for kind in kinds)
                raise TypeError(f"Build {type(self).__name__}: List {expected} Values in {name}, Not {value!r}")
        self._hold(**{name: values})
        return values


@dataclass(frozen=True, eq=False, repr=False)
class _Card(_Part):
    """A Part a Section Places; `columns` and `rows` Span the Section's Grid, and One Without Either Fills Its Row."""

    columns: int | None = field(default=None, kw_only=True)
    rows: int | None = field(default=None, kw_only=True)
    card: Card = field(init=False)

    def _said(self) -> Message:
        return self.card

    def _place(self, card: Card) -> None:
        if self.columns is not None or self.rows is not None:
            card.layout.CopyFrom(CardLayout(columns=self.columns or 0, rows=self.rows or 0))
        self._hold(card=card)


# === Public Functions === #


def metadata(label: str, identifier: str | None = None) -> Metadata:
    """A Part's Label and Identifier; One Not Stated Follows From the Label."""
    derived = ".".join(part.lower() for part in re.split(r"[\W_]+", label) if part)
    return Metadata(identifier=derived if identifier is None else identifier, label=label)


# === Private Functions === #

# === Entry Point === #
