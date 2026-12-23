# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Forms and Questions for the Operator."""

# === Imports === #

# Standard Library Imports
from collections.abc import Sequence
from typing import ClassVar

# Third Party Imports
from harmos import OperationError

# Local Imports
from ._generated.proto.host.v1.prompts_pb2 import PromptsCreateResponse
from ._generated.proto.model.v1.prompts_pb2 import PromptDefinition
from ._names import build_identifier
from ._parameters import Fields
from ._values import File

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class Prompt(Fields, what="Prompt"):
    """A Form for the Operator, With Its Fields Declared Like Parameters.

    `await ctx.prompt(Inspection(note="Steady"))` opens it with the values given here and returns an `Inspection` holding
    the values submitted. A field without a default opens blank unless it is given one, and must be answered unless its
    type allows None.
    """

    label: ClassVar[str] = ""
    description: ClassVar[str] = ""
    identifier: ClassVar[str] = ""

    def __init_subclass__(cls) -> None:
        super().__init_subclass__()
        where = f"Declare Prompt {cls.__name__}"
        if not cls.label.strip():
            raise ValueError(f'{where}: Give It a Label, as in label = "Charger Inspection"')
        for item in cls._parameters.values():
            if item.sweep or item._kind is File:
                raise TypeError(f"{where}: Ask for One Value in {item.name}, Not a Sweep or a File")
        if "identifier" not in vars(cls):
            cls.identifier = build_identifier(cls.__name__)

    def _definition(self, identifier: str, description: str | None) -> PromptDefinition:
        definition = PromptDefinition(
            metadata={"identifier": identifier, "label": self.label},
            message=self.description if description is None else description,
            fields=[item._definition() for item in self._parameters.values()],
        )
        stated = self._stated()
        for item in definition.fields:
            value = stated.get(item.metadata.identifier)
            if value is not None:
                item.ClearField("expression")
                if value.WhichOneof("kind") != "null":
                    item.expression.literal.CopyFrom(value)
        return definition


class PromptCancelled(OperationError):  # noqa: N818  # What happened, as asyncio names its own.
    """The Operator Cancelled a Prompt; the Step Fails Unless It Catches This."""

    def __init__(self, label: str) -> None:
        super().__init__(
            code="prompt_cancelled",
            message=f"Prompt {label}: The Operator Cancelled It",
            action="Run the Step Again to Answer It",
        )


# === Public Functions === #


def question(identifier: str, text: str, choices: Sequence[str]) -> PromptDefinition:
    if isinstance(choices, str) or len(choices) != len(set(choices)):
        raise ValueError(f"Ask {text}: Give Each Choice a Label of Its Own")
    return PromptDefinition(metadata={"identifier": identifier, "label": text}, message=text, choices=choices)


def answered(definition: PromptDefinition, response: PromptsCreateResponse) -> PromptsCreateResponse:
    if not response.accepted:
        raise PromptCancelled(definition.metadata.label)
    return response


# === Private Functions === #


# === Entry Point === #
