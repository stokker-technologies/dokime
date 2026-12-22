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
import warnings
from collections.abc import Iterable
from dataclasses import KW_ONLY, dataclass, field

# Third Party Imports
# Local Imports
from .._expressions import Expression
from .._generated.proto.model.v1.documents_pb2 import EVIDENCE_CARD_RECORDS, EVIDENCE_CARD_TRACEABILITY, Card, SectionRepeat, SummaryTile
from .._generated.proto.model.v1.documents_pb2 import Document as DocumentMessage
from .._generated.proto.model.v1.documents_pb2 import Layout as LayoutMessage
from .._generated.proto.model.v1.documents_pb2 import Section as SectionMessage
from .._generated.proto.model.v1.documents_pb2 import Summary as SummaryMessage
from ._parts import _Card, _Part, metadata
from ._plots import Plot, _expression

# Type Checking Imports

# === Public Exports === #


# === Constants === #

# === Types === #

type SectionCard = Plot | Summary | Text | Records | Traceability | Layout

# === Classes === #


@dataclass(frozen=True, eq=False, repr=False)
class Document(_Part):
    label: str
    _: KW_ONLY
    sections: "Iterable[Section]" = ()
    identifier: str | None = None
    message: DocumentMessage = field(init=False)

    def __post_init__(self) -> None:
        sections = [section.message for section in self._listed("sections", self.sections, Section)]
        self._hold(message=DocumentMessage(metadata=metadata(self.label, self.identifier), sections=sections))
        _warn_duplicate_cards(self.message.sections)


@dataclass(frozen=True, eq=False, repr=False)
class Repeat(_Part):
    """Repeats a Section Once per Distinct Value, Labelled From the Template."""

    value: Expression
    _: KW_ONLY
    label_template: str = ""
    order_by: Expression | None = None
    message: SectionRepeat = field(init=False)

    def __post_init__(self) -> None:
        order = _expression(self.order_by) if self.order_by is not None else None
        self._hold(message=SectionRepeat(value=_expression(self.value), label_template=self.label_template, order_by=order))


@dataclass(frozen=True, eq=False, repr=False)
class Tile(_Part):
    label: str
    value: Expression
    _: KW_ONLY
    unit: str = ""
    message: SummaryTile = field(init=False)

    def __post_init__(self) -> None:
        self._hold(message=SummaryTile(metadata=metadata(self.label), value=_expression(self.value), unit=self.unit))


@dataclass(frozen=True, eq=False, repr=False)
class Summary(_Card):
    label: str = "Summary"
    _: KW_ONLY
    tiles: Iterable[Tile] = ()

    def __post_init__(self) -> None:
        tiles = [tile.message for tile in self._listed("tiles", self.tiles, Tile)]
        self._place(Card(metadata=metadata(self.label), summary=SummaryMessage(tiles=tiles)))


@dataclass(frozen=True, eq=False, repr=False)
class Text(_Card):
    label: str
    markdown: str

    def __post_init__(self) -> None:
        self._place(Card(metadata=metadata(self.label), markdown=self.markdown))


@dataclass(frozen=True, eq=False, repr=False)
class Records(_Card):
    label: str = "Records"
    _: KW_ONLY
    identifier: str | None = None

    def __post_init__(self) -> None:
        self._place(Card(metadata=metadata(self.label, self.identifier), evidence=EVIDENCE_CARD_RECORDS))


@dataclass(frozen=True, eq=False, repr=False)
class Traceability(_Card):
    label: str = "Traceability"

    def __post_init__(self) -> None:
        self._place(Card(metadata=metadata(self.label), evidence=EVIDENCE_CARD_TRACEABILITY))


@dataclass(frozen=True, eq=False, repr=False)
class Layout(_Card):
    """A Borderless Grid: Its Cards Fill Columns of Relative Widths Left to Right, Then Wrap Onto the Next Row.

    No widths stacks the cards in one column; ``widths=[1, 1]`` sets two cards side by side and ``widths=[2, 1]`` gives
    the first column two thirds of the width. A card's ``columns`` and ``rows`` span this layout's columns and rows;
    the layout's own ``columns`` and ``rows`` span its section (of twelve columns) or its parent layout.
    """

    _: KW_ONLY
    cards: "Iterable[SectionCard]" = ()
    widths: Iterable[int] = ()

    def __post_init__(self) -> None:
        cards = [item.card for item in self._listed("cards", self.cards, _Card)]
        self._place(Card(arrangement=LayoutMessage(widths=self._listed("widths", self.widths, int), cards=cards)))


@dataclass(frozen=True, eq=False, repr=False)
class Section(_Part):
    label: str
    _: KW_ONLY
    cards: Iterable[SectionCard] = ()
    sections: "Iterable[Section]" = ()
    identifier: str | None = None
    repeat: Repeat | None = None
    collapsed: bool = False
    message: SectionMessage = field(init=False)

    def __post_init__(self) -> None:
        if self.repeat is not None and not isinstance(self.repeat, Repeat):
            raise TypeError("Build Section: Pass a Repeat Value in repeat")
        self._hold(
            message=SectionMessage(
                metadata=metadata(self.label, self.identifier),
                collapsed=self.collapsed,
                cards=[item.card for item in self._listed("cards", self.cards, _Card)],
                sections=[section.message for section in self._listed("sections", self.sections, Section)],
                repeat=self.repeat.message if self.repeat is not None else None,
            )
        )


# === Public Functions === #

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
                    f'Give Card "{title}" in Section "{section.metadata.label}" a Distinct Label or identifier: '
                    f'a Card in Section "{claimed[identity]}" Already Uses "{identity}"'
                )
                warnings.warn(message, UserWarning, stacklevel=3)
                continue
            claimed[identity] = section.metadata.label
        pending.extend(reversed(section.sections))


def _leaves(cards: Iterable[Card]) -> Iterable[Card]:
    for card in cards:
        if card.WhichOneof("body") == "arrangement":
            yield from _leaves(card.arrangement.cards)
        else:
            yield card


# === Entry Point === #
