# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""A Client Answers the Forms and Questions a Step Asks, and Cancels One."""

# === Imports === #

# Standard Library Imports
import unittest
from datetime import timedelta
from importlib.util import module_from_spec, spec_from_file_location
from pathlib import Path
from typing import Protocol, cast

# Third Party Imports
from harmos import CLASSIFICATION_PERMANENT

# Local Imports
from dokime_sdk import Client, Plugin, PromptAnswer, PromptQuestion, ResultStatus, Suite
from dokime_sdk.operations import OperationPolicy, RetryPolicy
from dokime_sdk.templates import Context, Parameter, Prompt, TestTemplate, criterion, step

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class Inspection(Prompt):
    label = "Charger Inspection"
    description = "Look at the Charger"
    note: Parameter[str] = Parameter("Note", default="")
    supply: Parameter[float] = Parameter("Supply Voltage", unit="V", min=0, max=30)
    passed: Parameter[bool] = Parameter("Passed", default=False)


class Bench(TestTemplate):
    @step("Inspect")
    async def inspect(self, ctx: Context) -> None:
        owner = cast(BenchPlugin, ctx.plugin)
        owner.inspections.append(await ctx.prompt(Inspection(note="Steady"), description="Look at the Indicator"))
        owner.door = await ctx.prompt("Is the Door Closed?", choices=["Yes", "No"])

    @step("Inspect Again", policy=OperationPolicy(retries=RetryPolicy(3, timedelta(milliseconds=1))), replay_safe=True)
    async def again(self, ctx: Context) -> None:
        owner = cast(BenchPlugin, ctx.plugin)
        owner.attempts += 1
        await ctx.prompt(owner.inspections[0])

    @criterion("Inspected")
    async def inspected(self, ctx: Context) -> bool:
        return True


class BenchSuite(Suite):
    templates = (Bench,)


class BenchPlugin(Plugin):
    version = "1.0.0"
    suites = (BenchSuite,)

    def __init__(self) -> None:
        super().__init__()
        self.inspections: list[Inspection] = []
        self.door = ""
        self.attempts = 0


class Host(Protocol):
    @property
    def client(self) -> Client: ...


class HostFactory(Protocol):
    async def start(self, story: unittest.IsolatedAsyncioTestCase) -> Host: ...


class PromptsStory(unittest.IsolatedAsyncioTestCase):
    async def test_a_form_is_submitted_and_a_cancelled_one_fails_its_step_once(self) -> None:
        specification = spec_from_file_location("prompts_host", Path(__file__).resolve().parents[1] / "support/host.py")
        assert specification is not None and specification.loader is not None
        module = module_from_spec(specification)
        specification.loader.exec_module(module)
        client = (await cast(HostFactory, module.Host).start(self)).client
        plugin = BenchPlugin()
        await client.plugins.register(plugin)
        questions: list[PromptQuestion] = []

        async def answer(question: PromptQuestion) -> PromptAnswer:
            questions.append(question)
            if question.choices:
                return PromptAnswer(question.choices[1])
            if plugin.inspections:
                return PromptAnswer(cancelled=True)
            # The Note Is Left Out, So It Keeps the Text the Step Opened It With.
            return PromptAnswer(values={"supply": 12.5, "passed": True})

        client.on_prompt(answer)
        cycle = await client.cycle(label="Prompts")
        execution = await cycle.execution((await client.cases.create(Bench))[0])
        await execution.start()
        async for _ in execution.watch():
            pass

        self.assertEqual(plugin.inspections, [Inspection(note="Steady", supply=12.5, passed=True)])
        self.assertEqual(plugin.door, "No")
        first, door, again = questions
        self.assertEqual((first.label, first.text), ("Charger Inspection", "Look at the Indicator"))
        self.assertEqual(
            [(field.label, field.unit, field.value) for field in first.fields][:2], [("Note", "", "Steady"), ("Supply Voltage", "V", None)]
        )
        self.assertEqual((door.text, door.choices), ("Is the Door Closed?", ("Yes", "No")))
        # The Second Form Opens With the First One's Answers, and Its Cancellation Is Not Retried.
        self.assertEqual((again.text, [field.value for field in again.fields]), ("Look at the Charger", ["Steady", 12.5, True]))
        self.assertEqual(plugin.attempts, 1)
        outcome = await execution.seal()
        self.assertNotEqual(outcome.status, ResultStatus.PASSED)
        self.assertIn("Prompt Charger Inspection: The Operator Cancelled It", outcome.reason)
        # A Program Reads the Kind and Code; the Text for People Never Names Them.
        (step,) = [step for step in (await client._transport.executions.steps(execution.identifier)).steps if step.HasField("detail")]
        self.assertEqual((step.detail.classification, step.detail.code), (CLASSIFICATION_PERMANENT, "prompt_cancelled"))
        self.assertNotIn("[", step.detail.message)


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
