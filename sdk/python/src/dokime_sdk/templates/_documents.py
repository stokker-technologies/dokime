# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Value Composition Of Canonical Document Messages."""

# === Imports === #

# Standard Library Imports
import re
import warnings
from collections.abc import Iterable

# Third Party Imports
# Local Imports
from .._generated.proto.model.v1.documents_pb2 import (
    EVIDENCE_CARD_RECORDS,
    EVIDENCE_CARD_TRACEABILITY,
    Card,
    CardLayout,
    SectionRepeat,
    SummaryTile,
)
from .._generated.proto.model.v1.documents_pb2 import Document as DocumentMessage
from .._generated.proto.model.v1.documents_pb2 import Layout as LayoutMessage
from .._generated.proto.model.v1.documents_pb2 import Section as SectionMessage
from .._generated.proto.model.v1.documents_pb2 import Summary as SummaryMessage
from .._generated.proto.model.v1.expressions_pb2 import DataExpression
from .._generated.proto.model.v1.metadata_pb2 import Metadata
from ._plots import Expression, Plot, _expression

# Type Checking Imports

# === Public Exports === #


# === Constants === #

# === Types === #

# === Classes === #


class Document:
    def __init__(self, label: str, *, sections: Iterable["Section"] = (), id: str | None = None) -> None:
        self.message = DocumentMessage(metadata=metadata(label))
        if id is not None:
            self.message.metadata.identifier = id
        for section in sections:
            if not isinstance(section, Section):
                raise TypeError("Document sections require Section values")
            self.message.sections.add().CopyFrom(section.message)
        _warn_duplicate_cards(self.message.sections)

    @property
    def label(self) -> str:
        return self.message.metadata.label


class Repeat:
    """Repeats a Section Once per Distinct Value, Labelled From the Template."""

    def __init__(self, value: Expression, *, label_template: str = "", order_by: Expression | None = None) -> None:
        self.message = SectionRepeat(value=_expression(value), label_template=label_template)
        if order_by is not None:
            self.message.order_by.CopyFrom(_expression(order_by))


class Tile:
    def __init__(self, label: str, value: Expression, *, unit: str = "") -> None:
        self.message = SummaryTile(metadata=metadata(label), value=_expression(value), unit=unit)


class Summary:
    def __init__(self, label: str = "Summary", *, tiles: Iterable[Tile] = (), columns: int | None = None, rows: int | None = None) -> None:
        self.label = label
        self.columns = columns
        self.rows = rows
        self.message = SummaryMessage()
        for tile in tiles:
            if not isinstance(tile, Tile):
                raise TypeError("Summary tiles require Tile values")
            self.message.tiles.add().CopyFrom(tile.message)


class Text:
    def __init__(self, label: str, markdown: str, *, columns: int | None = None, rows: int | None = None) -> None:
        self.card = _placed(Card(metadata=metadata(label), markdown=markdown), columns, rows)


class Records:
    def __init__(self, label: str = "Records", *, id: str | None = None, columns: int | None = None, rows: int | None = None) -> None:
        self.card = _placed(Card(metadata=metadata(label), evidence=EVIDENCE_CARD_RECORDS), columns, rows)
        if id is not None:
            self.card.metadata.identifier = id


class Traceability:
    def __init__(self, label: str = "Traceability", *, columns: int | None = None, rows: int | None = None) -> None:
        self.card = _placed(Card(metadata=metadata(label), evidence=EVIDENCE_CARD_TRACEABILITY), columns, rows)


class Layout:
    """A Borderless Grid: Its Cards Fill Columns of Relative Widths Left to Right, Then Wrap Onto the Next Row.

    No widths stacks the cards in one column; ``widths=[1, 1]`` sets two cards side by side and ``widths=[2, 1]`` gives
    the first column two thirds of the width. A card's ``columns`` and ``rows`` span this layout's columns and rows;
    the layout's own ``columns`` and ``rows`` span its section (of twelve columns) or its parent layout.
    """

    def __init__(
        self,
        *,
        cards: Iterable["SectionCard"] = (),
        widths: Iterable[int] = (),
        columns: int | None = None,
        rows: int | None = None,
    ) -> None:
        message = LayoutMessage(widths=list(widths))
        for item in cards:
            message.cards.add().CopyFrom(_card(item))
        self.card = _placed(Card(arrangement=message), columns, rows)


type SectionCard = Plot | Summary | Text | Records | Traceability | Layout | Card


class Section:
    def __init__(
        self,
        label: str,
        *,
        cards: Iterable[SectionCard] = (),
        sections: Iterable["Section"] = (),
        id: str | None = None,
        repeat: Repeat | None = None,
        collapsed: bool = False,
    ) -> None:
        self.message = SectionMessage(metadata=metadata(label), collapsed=collapsed)
        if id is not None:
            self.message.metadata.identifier = id
        for item in cards:
            self.message.cards.add().CopyFrom(_card(item))
        for section in sections:
            if not isinstance(section, Section):
                raise TypeError("Section sections require Section values")
            self.message.sections.add().CopyFrom(section.message)
        if repeat is not None:
            if not isinstance(repeat, Repeat):
                raise TypeError("Section repeat requires a Repeat value")
            self.message.repeat.CopyFrom(repeat.message)


# === Public Functions === #


def metadata(label: str) -> Metadata:
    return Metadata(identifier=".".join(part.lower() for part in re.split(r"[\W_]+", label) if part), label=label)


# === Private Functions === #


def _warn_duplicate_cards(sections: Iterable[SectionMessage]) -> None:
    claimed: dict[str, str] = {}
    pending = list(reversed(list(sections)))
    while pending:
        section = pending.pop()
        for card in _leaves(section.cards):
            identity = card.metadata.identifier
            if not identity:
                continue
            if identity in claimed:
                title = card.metadata.label or identity
                message = (
                    f'Give Card "{title}" in Section "{section.metadata.label}" a Distinct Title or ID: '
                    f'a Card in Section "{claimed[identity]}" Already Uses "{identity}"'
                )
                warnings.warn(message, UserWarning, stacklevel=3)
                continue
            claimed[identity] = section.metadata.label
        pending.extend(reversed(section.sections))


def _card(item: SectionCard) -> Card:
    if isinstance(item, Plot):
        return _placed(Card(metadata=item.message.metadata, plot=item.message), item.columns, item.rows)
    if isinstance(item, Summary):
        return _placed(Card(metadata=metadata(item.label), summary=item.message), item.columns, item.rows)
    if isinstance(item, (Text, Records, Traceability, Layout)):
        return item.card
    if isinstance(item, Card):
        return item
    raise TypeError("Section cards require Plot, Summary, Text, Records, Traceability, Layout or Card values")


def _placed(card: Card, columns: int | None, rows: int | None) -> Card:
    """Records a Card's Spans; One Without Either Fills Its Row."""
    if columns is not None or rows is not None:
        card.layout.CopyFrom(CardLayout(columns=columns or 0, rows=rows or 0))
    return card


def _leaves(cards: Iterable[Card]) -> Iterable[Card]:
    for card in cards:
        if card.WhichOneof("body") == "arrangement":
            yield from _leaves(card.arrangement.cards)
        else:
            yield card


def expression_label(value: DataExpression) -> str:
    if value.label:
        return value.label
    kind = value.WhichOneof("kind")
    if kind in ("stream", "record"):
        return getattr(value, kind).field
    if kind in ("aggregate", "transform"):
        return expression_label(getattr(value, kind).input)
    return "Value"


# === Entry Point === #
