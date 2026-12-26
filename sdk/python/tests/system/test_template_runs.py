# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""A Test Runs a Template in One Call Against a Throwaway Host."""

# === Imports === #

# Standard Library Imports
import os
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import IsolatedAsyncioTestCase
from unittest.mock import patch

# Third Party Imports
from dokime_sdk import Plugin, PromptAnswer, PromptQuestion, ResultStatus, Suite
from dokime_sdk.templates import Context, Field, Parameter, Parameters, Prompt, Record, TestTemplate, criterion, step
from dokime_sdk.testing import host

# Local Imports
from tests.support.host import Host

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class LoadParameters(Parameters):
    load: Parameter[float] = Parameter("Load", unit="A", default=1.0)


class Inspection(Prompt):
    label = "Charger Inspection"
    note: Parameter[str] = Parameter("Note", default="")
    passed: Parameter[bool] = Parameter("Passed", default=False)


class Inspected(Record):
    note: Field[str] = Field("Note")
    passed: Field[bool] = Field("Passed")
    load: Field[float] = Field("Load", unit="A")


class ChargerTestTemplate(TestTemplate):
    parameters: LoadParameters
    records = (Inspected,)

    @step("Inspect")
    async def inspect(self, ctx: Context) -> None:
        if await ctx.prompt("Is the Door Closed?", choices=["Yes", "No"]) == "Yes":
            seen = await ctx.prompt(Inspection(note="Steady"), description="Look at the Indicator")
            await ctx.record(Inspected(note=seen.note, passed=seen.passed, load=self.parameters.load))

    @criterion("Accepted")
    async def accepted(self, ctx: Context) -> bool:
        return (await ctx.records(Inspected).last()).passed


class ChargerSuite(Suite):
    templates = (ChargerTestTemplate,)


class ChargerPlugin(Plugin):
    version = "1.0.0"
    suites = (ChargerSuite,)


ANSWERS = {"Is the Door Closed?": "Yes", "Look at the Indicator": Inspection(passed=True)}


class TemplateRunStory(IsolatedAsyncioTestCase):
    def setUp(self) -> None:
        # The Command Comes From PATH, and Its Folders Land Where This Test Can See Them.
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.temporary = Path(folder.name)
        path = os.pathsep.join((str(Host.fixture("dokime").parent), os.environ["PATH"]))
        environment = patch.dict(os.environ, {name: folder.name for name in ("TEMP", "TMP", "TMPDIR")} | {"PATH": path})
        environment.start()
        self.addCleanup(environment.stop)

    async def test_one_call_runs_a_template_and_returns_its_result(self) -> None:
        async with host() as client:
            await client.plugins.register(ChargerPlugin())
            run = await client.run(ChargerTestTemplate, LoadParameters(load=5.0), answers=ANSWERS)

            async def fail(question: PromptQuestion) -> PromptAnswer | str:
                return PromptAnswer(values={"passed": False}) if question.fields else "Yes"

            runs = await client.run_all(ChargerTestTemplate, [LoadParameters(load=1.0), LoadParameters(load=2.0)], answers=fail)
        # The Results Stay Readable After the Host Is Gone, and the Prefilled Note Was Left as It Was.
        self.assertEqual(run.outcome.status, ResultStatus.PASSED)
        self.assertEqual(run.records(Inspected).last(), Inspected(note="Steady", passed=True, load=5.0))
        self.assertEqual([one.outcome.status for one in runs], [ResultStatus.FAILED] * 2)
        self.assertEqual([one.parameters["load"] for one in runs], [1.0, 2.0])
        self.assertEqual(list(self.temporary.glob("dokime-throwaway-*")), [])

    async def test_a_prompt_without_an_answer_and_an_answer_without_a_prompt_are_errors(self) -> None:
        async with host() as client:
            await client.plugins.register(ChargerPlugin())
            with self.assertRaisesRegex(ValueError, "Answer Prompt Look at the Indicator: The Run Asked This Without"):
                await client.run(ChargerTestTemplate, answers={"Is the Door Closed?": "Yes"})
            with self.assertRaisesRegex(ValueError, "No Prompt Asked Look at the Lamp"):
                await client.run(ChargerTestTemplate, answers=ANSWERS | {"Look at the Lamp": "Yes"})

    async def test_a_failing_test_leaves_no_host_behind(self) -> None:
        with self.assertRaisesRegex(AssertionError, "Measured Too Little"):
            async with host():
                raise AssertionError("Measured Too Little")
        self.assertEqual(list(self.temporary.glob("dokime-throwaway-*")), [])


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
