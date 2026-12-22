# SPDX-License-Identifier: Apache-2.0

"""A Failing Observer Leaves a Noted Hole While the Execution Completes, Unless It Is Strict."""

# === Imports === #

import asyncio
import runpy
from pathlib import Path
from unittest import IsolatedAsyncioTestCase

import dokime_sdk.templates
from dokime_sdk import Execution, Outcome, Plugin, Suite
from dokime_sdk._generated.proto.host.v1.evidence.notes_pb2 import (
    AnnotationOwner,
    AnnotationOwnerOwner,
    AnnotationSelection,
    ExecutionNoteOwner,
    OperatorNote,
)
from dokime_sdk._values import Termination
from dokime_sdk.operations import Context
from dokime_sdk.templates import Field, Observer, Stream, TestTemplate, step

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class Attempt(Stream):
    identifier = "probe"
    count: Field[int] = Field("Attempts")


class FailingObserverStory(IsolatedAsyncioTestCase):
    async def test_a_failed_sample_stays_a_noted_hole_and_the_execution_completes(self) -> None:
        execution, outcome, notes = await self._run(strict_samples=False)
        self.assertEqual(outcome.termination, Termination.COMPLETED, outcome.reason)

        # The First Sample Is Missing, and the Operator Reads Which Observer Failed, Why and When It Recovered.
        rows = [row.value.count async for page in execution.samples("probe.probe", row_type=Attempt).pages() for row in page]
        self.assertEqual(rows, [2])
        failed, recovered = sorted(notes, key=lambda note: "Recovered" in note.message)
        self.assertIn("Observer probe.probe Failed; Its Samples Stay a Hole Until It Recovers", failed.message)
        self.assertIn("Observer probe.probe Recovered; Its Hole of 1 Samples Is Recorded as a Gap", recovered.message)
        self.assertTrue(all("Probe Disconnected" in note.message and note.author == "probe" for note in notes))

    async def test_a_strict_observer_fails_the_execution_at_its_first_failed_sample(self) -> None:
        _, outcome, notes = await self._run(strict_samples=True)
        self.assertEqual(outcome.termination, Termination.INTERRUPTED, outcome.reason)
        self.assertIn("probe.probe", outcome.reason)
        self.assertIn("Probe Disconnected", outcome.reason)
        self.assertEqual(notes, [])

    async def _run(self, *, strict_samples: bool) -> tuple[Execution, Outcome, list[OperatorNote]]:
        entered = asyncio.Event()
        sampled: asyncio.Queue[int] = asyncio.Queue()
        calls = 0

        class Probe(Observer):
            streams = (Attempt,)
            strict = strict_samples

            async def sample(self, ctx: Context) -> Attempt:
                nonlocal calls
                calls += 1
                await sampled.put(calls)
                if calls == 1:
                    raise RuntimeError("Probe Disconnected")
                return Attempt(count=calls)

        class Measure(TestTemplate):
            observers = (Probe,)

            @step("Wait for the Probe")
            async def wait(self, ctx: "dokime_sdk.templates.Context") -> None:
                entered.set()
                while await sampled.get() < (1 if strict_samples else 2):
                    pass

        class ProbeSuite(Suite):
            templates = (Measure,)

        class ProbePlugin(Plugin):
            version = "1.0.0"
            suites = (ProbeSuite,)
            observers = (Probe,)

        # Sample Once Into the Failure, Then Once More After It While the Step Waits.
        support = Path(__file__).resolve().parents[1] / "support/host.py"
        host = await runpy.run_path(str(support))["Host"].start(self, manual_clock=True)
        await host.client.plugins.register(ProbePlugin())
        cycle = await host.client.cycle(label="Failing Observer")
        execution = await cycle.execution((await host.client.cases.materialize(Measure))[0])
        await execution.start()
        await entered.wait()
        await host.advance(1_000_000_000)
        if not strict_samples:
            await host.advance(2_000_000_000)
        async for _ in execution.watch():
            pass
        outcome = await execution.seal()

        # Read the Notes the Host Wrote on the Execution.
        owner = AnnotationOwnerOwner(execution=ExecutionNoteOwner(cycle_id=cycle.identifier, execution_id=execution.identifier))
        listed = await host.client._transport.evidence.notes.list(AnnotationSelection(owner=AnnotationOwner(owner=owner)))
        return execution, outcome, list(listed.notes)


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
