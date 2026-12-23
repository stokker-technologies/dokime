# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Class Materialization and Scoped Execution State."""

# === Imports === #

# Standard Library Imports
import re
import runpy
import unittest
from datetime import timedelta
from pathlib import Path
from typing import Any, cast

# Third Party Imports
from harmos import plugin
from harmos._generated.proto.plugin.v1.invocation_pb2 import Request

import dokime_sdk.operations
import dokime_sdk.templates

# Local Imports
from dokime_sdk import Client, Plugin, ResultStatus, Suite
from dokime_sdk.operations import OperationError, OperationPolicy, RetryPolicy
from dokime_sdk.templates import (
    Case,
    Check,
    Context,
    Field,
    Observer,
    Parameter,
    Parameters,
    Record,
    Step,
    Stream,
    Termination,
    TestTemplate,
    UInt64,
    criterion,
    materialize,
    step,
)

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class MaterializationStory(unittest.IsolatedAsyncioTestCase):
    async def test_scoped_class_handlers_share_execution_state_and_plugin(self) -> None:
        class ChannelsParameters(Parameters):
            channels: Parameter[list[int]] = Parameter("Channels")

        class ChannelsTestTemplate(TestTemplate):
            parameters: ChannelsParameters

            @materialize
            def channels(self) -> Case:
                channels = self.parameters.channels
                return Case(
                    steps=[Step("Read", self.measure, identifier=f"channel_{item}", arguments={"channel": item}) for item in channels]
                )

            async def initialize(self, ctx: Context) -> None:
                self.measured: list[int] = []
                cast(ChannelsPlugin, ctx.plugin).events.append((ctx.execution, "initialize"))

            @step("Measure")
            async def measure(self, ctx: Context, *, channel: int) -> None:
                self.measured.append(channel * channel)
                cast(ChannelsPlugin, ctx.plugin).events.append((ctx.execution, channel))

            @criterion("All Channels")
            async def all_channels(self, ctx: Context) -> list[Check]:
                return [Check("Channels", len(self.measured), equals=2), Check("Highest", max(self.measured), min=0.5, max=16, unit="V")]

            async def cleanup(self, ctx: Context) -> None:
                cast(ChannelsPlugin, ctx.plugin).events.append((ctx.execution, ctx.termination))

        class ChannelsSuite(Suite):
            templates = [ChannelsTestTemplate]

        class ChannelsPlugin(Plugin):
            version = "1.0.0"
            suites = [ChannelsSuite]

            def __init__(self) -> None:
                self.events: list[tuple[str, object]] = []
                super().__init__()

        author = ChannelsPlugin()
        template = author._suites[0].templates[0]
        case = template.build({"channels": [2, 4]}).message
        self.assertEqual([item.operation for item in case.steps], ["channels.channels.channels.measure"] * 2)
        handlers = {definition.id: (definition, handler) for definition, handler in author._plugin._registrations()[0]}
        for execution in ("first", "second"):
            origin = {"plugin_run": {"plugin": author.identifier, "template": template.identifier, "test_case": case}}
            transport = plugin.Context(Request(scope=execution, attempt=1), author.identifier, {})
            for name, arguments in (
                ("initialize", {}),
                ("measure", {"step": "channels.channels.channels.channel_2"}),
                ("measure", {"step": "channels.channels.channels.channel_4"}),
                ("all_channels", {"criterion": "channels.channels.channels.all_channels"}),
                ("cleanup", {"termination": Termination.COMPLETED.value}),
            ):
                definition, handler = handlers[f"channels.channels.channels.{name}"]
                request = cast(Any, definition.request)(execution=execution, test_case=case, origin=origin, **arguments)
                result = await handler(transport, request)
                if name == "all_channels":
                    channels, highest = cast(Any, result).checks.checks
                    self.assertEqual((channels.value.integer, channels.equals.integer, channels.HasField("max")), (2, 2, False))
                    self.assertEqual((highest.label, highest.min.number, highest.max.integer, highest.unit), ("Highest", 0.5, 16, "V"))
        self.assertEqual(
            author.events, [(execution, item) for execution in ("first", "second") for item in ("initialize", 2, 4, Termination.COMPLETED)]
        )
        self.assertFalse(author._sessions)

        # An Edited Case Is Refused Before Any Handler Runs.
        author.events.clear()
        case.steps[0].metadata.label = "Edited"
        origin = {"plugin_run": {"plugin": author.identifier, "template": template.identifier, "test_case": case}}
        transport = plugin.Context(Request(scope="edited", attempt=1), author.identifier, {})
        definition, handler = handlers["channels.channels.channels.initialize"]
        with self.assertRaisesRegex(ValueError, "Run channels.channels.channels: Create the Case Again"):
            await handler(transport, cast(Any, definition.request)(execution="edited", test_case=case, origin=origin))
        self.assertFalse(author.events)

    async def test_plugin_observers_use_the_actual_plugin_without_execution_fields(self) -> None:
        contexts: list[dokime_sdk.operations.Context] = []

        class Reading(Stream):
            identifier = "observer.reading"
            count: Field[int] = Field("Readings")

        class ReadingObserver(Observer):
            streams = (Reading,)

            async def sample(self, ctx: dokime_sdk.operations.Context) -> Reading:
                contexts.append(ctx)
                owner = cast(ObserverPlugin, ctx.plugin)
                owner.reading_count += 1
                return Reading(count=owner.reading_count)

        class ObserverPlugin(Plugin):
            observers = (ReadingObserver,)
            version = "1.0.0"

            def __init__(self) -> None:
                self.reading_count = 0
                super().__init__()

        author = ObserverPlugin()
        definition, handler, observing = author._plugin._registrations()[1][0]
        self.assertTrue(observing)
        self.assertEqual(definition.id, "observer.reading")
        transport = plugin.Context(Request(attempt=1), author.identifier, {})
        assert definition.on_start is not None
        await definition.on_start(transport)
        for expected in (1, 2):
            result = await cast(Any, handler)(transport)
            self.assertEqual(result.count, expected)
        for context in contexts:
            self.assertIs(context.plugin, author)
            self.assertFalse(hasattr(context, "execution"))
            self.assertFalse(hasattr(context, "parameters"))


class NativeAuthoringStory(unittest.IsolatedAsyncioTestCase):
    async def test_host_refuses_parameter_constraints_before_materialization(self) -> None:
        materialized: list[object] = []

        class RadioParameters(Parameters):
            channel: Parameter[int] = Parameter("Wi-Fi Channel", choices=(1, 6, 11), default=6)
            country: Parameter[str] = Parameter("Country Code", choices=("CH", "DE"), default="CH")
            power: Parameter[float] = Parameter("Power", min=0.0, max=10.0, default=5.0)

        class RadioTestTemplate(TestTemplate):
            parameters: RadioParameters

            @materialize
            def create(self) -> Case:
                materialized.append(self.parameters)
                return Case()

            @step("Read")
            async def read(self, ctx: Context) -> None:
                if self.parameters.channel != 6:
                    raise ValueError("Select Wi-Fi Channel 6")

            @criterion("Declared Parameters")
            async def resolved_parameters(self, ctx: Context) -> bool:
                values = self.parameters
                return (values.channel, values.country, values.power) == (6, "CH", 5.0)

        class RadioSuite(Suite):
            templates = (RadioTestTemplate,)

        class RadioPlugin(Plugin):
            version = "1.0.0"
            suites = (RadioSuite,)

        mechanical = Path(__file__).resolve().parents[2] / "tests/support/host.py"
        host = await runpy.run_path(str(mechanical))["Host"].start(self)
        client = cast(Client, host.client)
        await client.plugins.register(RadioPlugin())
        for refused, label in (
            (RadioParameters(channel=2), "Wi-Fi Channel"),
            (RadioParameters(country="XX"), "Country Code"),
            (RadioParameters(power=11.0), "Power"),
        ):
            materialized.clear()
            with self.assertRaises(OperationError) as raised:
                await client.cases.create(RadioTestTemplate, [refused])
            self.assertIn(label, str(raised.exception))
            self.assertFalse(materialized)
        cases = await client.cases.create(RadioTestTemplate)
        cycle = await client.cycle(label="Radio")
        execution = await cycle.execution(cases[0])
        async for _ in execution.run():
            pass
        self.assertEqual((await execution.seal()).status, ResultStatus.PASSED)

    async def test_counts_keep_the_host_resolved_values_through_materialization(self) -> None:
        class DurationParameters(Parameters):
            duration_min: Parameter[UInt64] = Parameter("Duration", unit="min", default=240, min=1)

        class DurationTestTemplate(TestTemplate):
            parameters: DurationParameters

            @step("Wait")
            async def wait(self, ctx: Context) -> None:
                pass

            @criterion("Waited")
            async def waited(self, ctx: Context) -> bool:
                return True

        class DurationSuite(Suite):
            templates = [DurationTestTemplate]

        class DurationPlugin(Plugin):
            version = "1.0.0"
            suites = [DurationSuite]

        mechanical = Path(__file__).resolve().parents[2] / "tests/support/host.py"
        host = await runpy.run_path(str(mechanical))["Host"].start(self)
        client = cast(Client, host.client)
        registered = await client.plugins.register(DurationPlugin())
        defaulted = await client.cases.create(DurationTestTemplate)
        chosen = await client.cases.create(DurationTestTemplate, [DurationParameters(duration_min=5)])
        self.assertEqual([len(defaulted), len(chosen)], [1, 1])
        # Steps Rebuild the Case From the Frozen Values, So a Count Must Survive Execution Too.
        cycle = await client.cycle(label="Durations")
        execution = await cycle.execution(defaulted[0])
        async for _ in execution.run():
            pass
        self.assertEqual((await execution.seal()).status, ResultStatus.PASSED)
        await registered.unregister()

    async def test_class_template_materialization_retry_and_artifacts_through_host(self) -> None:
        instances: list[list[int]] = []
        attempts: list[tuple[int, int]] = []
        lifecycle: list[tuple[str, object]] = []
        refusals: list[bool] = []

        class ChannelsParameters(Parameters):
            channels: Parameter[list[int]] = Parameter("Channels")

        class Measured(Record):
            square: Field[int] = Field("Square")

        class ChannelsTestTemplate(TestTemplate):
            parameters: ChannelsParameters
            records = (Measured,)

            def __init__(self) -> None:
                self.measured_channels: list[int] = []

            @materialize
            def channels_case(self) -> Case:
                channels = self.parameters.channels
                return Case(
                    steps=[Step("Measure", self.measure, identifier=f"channel_{item}", arguments={"channel": item}) for item in channels]
                )

            async def initialize(self, ctx: Context) -> None:
                instances.append(self.measured_channels)

            @step("Measure", policy=OperationPolicy(retries=RetryPolicy(2, timedelta(milliseconds=100))), replay_safe=True)
            async def measure(self, ctx: Context, *, channel: int) -> None:
                attempts.append((channel, ctx.attempt))
                if channel == 2 and ctx.attempt == 1:
                    raise dokime_sdk.operations.OperationError(
                        "transient", code="retry_measurement", message="Measurement Requires Another Attempt", action="Retry Measurement"
                    )
                measured = channel * channel
                await ctx.artifact(f"channel_{channel}.bin", measured.to_bytes(4, "big"))
                self.measured_channels.append(measured)
                await ctx.record(Measured(square=measured))

            @criterion("All Channels")
            async def all_channels(self, ctx: Context) -> bool:
                squares = [(await ctx.records(Measured, step=f"channel_{item}").last()).square for item in self.parameters.channels]
                for selected, refusal in (
                    (self.measure, "measure: Several.*: channel_2, channel_4"),
                    ("channel_3", "channel_3: Name.*channel_4"),
                ):
                    try:
                        ctx.records(Measured, step=selected)
                    except ValueError as error:
                        refusals.append(re.search(refusal, str(error)) is not None)
                return squares == self.measured_channels == [4, 16]

        class ChannelsSuite(Suite):
            templates = [ChannelsTestTemplate]

        class ChannelsPlugin(Plugin):
            version = "1.0.0"
            suites = [ChannelsSuite]

            async def initialize(self, ctx: dokime_sdk.operations.Context) -> None:
                lifecycle.append(("initialize", ctx.plugin))

            async def finalize(self, ctx: dokime_sdk.operations.Context) -> None:
                lifecycle.append(("finalize", ctx.plugin))

        mechanical = Path(__file__).resolve().parents[2] / "tests/support/host.py"
        host = await runpy.run_path(str(mechanical))["Host"].start(self)
        client = cast(Client, host.client)
        author = ChannelsPlugin()
        registered = await client.plugins.register(author)
        self.assertEqual(lifecycle, [("initialize", author)])
        cases = await client.cases.create(ChannelsTestTemplate, [ChannelsParameters(channels=[2, 4])])
        self.assertEqual(len(cases), 1)
        self.assertEqual(instances, [])
        for _ in range(2):
            cycle = await client.cycle(label="Channel Measurements")
            execution = await cycle.execution(cases[0])
            async for _ in execution.run():
                pass
            outcome = await execution.seal()
            self.assertEqual(outcome.status, ResultStatus.PASSED)
            self.assertEqual((await execution.records(Measured, step="channel_4").last()).square, 16)
            with self.assertRaisesRegex(ValueError, "channel_3: Name a Step This Case Runs: channel_2, channel_4"):
                execution.records(Measured, step="channel_3")
            await cycle.seal()
            self.assertTrue(await cycle.evidence())
        self.assertEqual(instances, [[4, 16], [4, 16]])
        self.assertEqual(attempts, [(2, 1), (2, 2), (4, 1)] * 2)
        self.assertEqual(refusals, [True] * 4)
        self.assertFalse(author._sessions)
        await registered.unregister()
        self.assertEqual(lifecycle, [("initialize", author), ("finalize", author)])


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
