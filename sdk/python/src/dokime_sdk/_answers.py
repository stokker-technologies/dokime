# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Prepared Answers to the Prompts of One Run."""

# === Imports === #

# Standard Library Imports
from collections.abc import Awaitable, Callable, Mapping

# Third Party Imports
# Local Imports
from ._prompts import Prompt
from ._values import PromptAnswer, PromptQuestion, decode

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# A Choice's Label, a Prompt Holding the Fields to Change, or the Whole Answer.
type Answer = str | Prompt | PromptAnswer
type Answering = Mapping[str, Answer] | Callable[[PromptQuestion], Awaitable[Answer]]

# === Classes === #


class Answers:
    """Answers by a Prompt's Text or Label, or From a Function; What No Prompt Asked For Is an Error Once the Run Ends."""

    def __init__(self, stated: Answering) -> None:
        self._ask = None if isinstance(stated, Mapping) else stated
        self._stated = dict(stated) if isinstance(stated, Mapping) else {}
        self._unasked = set(self._stated)

    async def __call__(self, question: PromptQuestion) -> PromptAnswer:
        if self._ask is not None:
            return _answer(await self._ask(question))
        for name in (question.text, question.label):
            if name in self._stated:
                self._unasked.discard(name)
                return _answer(self._stated[name])
        name = question.text or question.label
        raise ValueError(f"Answer Prompt {name}: The Run Asked This Without a Prepared Answer; Add It to answers Under That Name")

    def settle(self) -> None:
        if self._unasked:
            names = ", ".join(sorted(self._unasked))
            raise ValueError(f"Answer Prompts: No Prompt Asked {names}; Name Each Answer After Its Prompt's Text or Label")


# === Public Functions === #

# === Private Functions === #


def _answer(value: Answer) -> PromptAnswer:
    if isinstance(value, str):
        return PromptAnswer(choice=value)
    if isinstance(value, Prompt):
        # Only What Was Set Travels, So Every Other Field Keeps What the Step Prefilled.
        return PromptAnswer(values={name: decode(item) for name, item in value._stated().items()})
    return value


# === Entry Point === #
