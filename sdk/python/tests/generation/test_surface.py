# ***
#
# Starter Project
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Type-Check the Three SDK Public Homes and Bound Client Flow."""

# === Imports === #

# Standard Library Imports
from typing import Any, assert_type

# Third Party Imports
from google.protobuf.timestamp_pb2 import Timestamp

# Local Imports
import dokime_sdk.operations
import dokime_sdk.templates
from dokime_sdk import (
    Artifact,
    Case,
    Client,
    CriterionResult,
    Cycle,
    Evidence,
    Execution,
    Gap,
    Note,
    Outcome,
    Plugin,
    Progress,
    StreamRow,
    Suite,
)
from dokime_sdk.operations import Context, Model, Request, Resource, Secret, Setting, Settings, StreamSubscription, Visibility, operation
from dokime_sdk.templates import (
    Expression,
    Field,
    FieldExpression,
    Filter,
    LogMatch,
    Parameter,
    Parameters,
    Prompt,
    Record,
    RecordRow,
    Source,
    Statistics,
    Stream,
    TestTemplate,
    TextObserver,
    criterion,
    step,
)

# Type Checking Imports

# === Public Exports === #

# === Constants === #


# === Types === #

# === Classes === #


class Echoed(Model):
    confirmed: bool


class Echo(Request[Echoed]):
    confirmed: bool


class Reset(Request[None]):
    pass


class ConnectionSettings(Settings):
    api_address: str = Setting.text("Remote API Address", default="127.0.0.1:30059")


TOKEN = Secret("Remote API Token", identifier="api_token")


class RemoteApi(Resource):
    async def open(self, ctx: Context) -> None:
        assert_type(ctx.settings(ConnectionSettings), ConnectionSettings)
        assert_type(ctx.settings(ConnectionSettings).api_address, str)
        assert_type(await ctx.secret(TOKEN), str)


class ConfirmationParameters(Parameters):
    attempts: Parameter[int] = Parameter("Attempts", default=1)


class DeviceLog(TextObserver):
    source = Source.host("/var/log/device.log")


class Confirmation(Record):
    confirmed: Field[bool] = Field("Confirmed")


class Counter(Stream):
    identifier = "example.counter"
    value: Field[int] = Field("Count")
    drift: Field[float | None] = Field("Drift", default=None)


class Inspection(Prompt):
    label = "Inspection"
    note: Parameter[str] = Parameter("Note", default="")
    passed: Parameter[bool] = Parameter("Passed", default=False)


class ConfirmationTestTemplate(TestTemplate):
    parameters: ConfirmationParameters
    records = (Confirmation,)

    @step("Confirm")
    async def confirm(self, ctx: dokime_sdk.templates.Context) -> None:
        assert_type(await ctx.prompt("Continue?", choices=["Yes", "No"]), str)
        assert_type(ConfirmationParameters.attempts, Parameter[int])
        assert_type(self.parameters.attempts, int)
        await ctx.record(Confirmation(confirmed=True))
        assert_type(await ctx.records(Confirmation, step=self.confirm).last(), Confirmation)

    @criterion("Confirmed")
    async def confirmed(self, ctx: dokime_sdk.templates.Context) -> bool:
        return (await ctx.records(Confirmation, step=self.confirm).last()).confirmed


class CaptureSuite(Suite):
    templates = (ConfirmationTestTemplate,)


class ExamplePlugin(Plugin):
    version = "1.0.0"
    suites = (CaptureSuite,)


# === Public Functions === #


async def inspect(ctx: dokime_sdk.templates.Context) -> None:
    inspection = await ctx.prompt(Inspection(note="Steady"), description="Look at the Indicator")
    assert_type(inspection, Inspection)
    assert_type(inspection.passed, bool)


def fields_surface() -> None:
    assert_type(Counter.value, FieldExpression[int])
    assert_type(Counter.value.max() * 2, Expression)
    assert_type(Counter(value=1).value, int)
    assert_type(Confirmation.confirmed == True, Filter)  # noqa: E712  # The comparison is the filter.
    assert_type(Counter.named("Second", identifier="second"), type[Counter])


async def statistics_surface(ctx: dokime_sdk.templates.Context) -> None:
    assert_type(await ctx.statistics(Counter.value), Statistics[int])
    assert_type(await ctx.statistics(Counter.drift), Statistics[float])
    assert_type(await ctx.samples(Counter).count(), int)


async def matches_surface(ctx: dokime_sdk.templates.Context) -> None:
    assert_type(await ctx.records(DeviceLog.matches).last(), LogMatch)
    assert_type(await ctx.statistics(DeviceLog.stream.hits), Statistics[int])


async def subscription_surface(ctx: dokime_sdk.operations.Context) -> None:
    assert_type(await ctx.resource(RemoteApi), RemoteApi)
    subscription = await ctx.subscribe(Counter, max_item_bytes=4096)
    assert_type(subscription, StreamSubscription[Counter])
    async for item in subscription:
        assert_type(item, StreamRow[Counter] | Gap)
        if isinstance(item, Gap):
            assert_type(item.missed, int)
        else:
            assert_type(item.value, Counter)
            assert_type(item.source, Timestamp)
            assert_type(item.received, Timestamp)
    await subscription.close()


@operation("example.echo", visibility=Visibility.PUBLIC)
async def echo(ctx: dokime_sdk.operations.Context, request: Echo) -> Echoed:
    assert_type(ctx.plugin, Plugin)
    return Echoed(confirmed=request.confirmed)


async def client_surface(client: Client) -> None:
    await client.plugins.register(ExamplePlugin())
    cycle = await client.cycle(label="Capture")
    assert_type(cycle, Cycle)
    cases = await client.cases.create(ConfirmationTestTemplate)
    assert_type(cases, list[Case])
    for case in cases:
        execution = await cycle.execution(case)
        assert_type(execution, Execution)
        async for progress in execution.run():
            assert_type(progress, Progress)
        assert_type(await execution.seal(), Outcome)
        assert_type(await execution.evidence(), bytes)
        async for row in execution.records(Confirmation).follow():
            assert_type(row.value, Confirmation)
        samples = execution.samples(Counter)
        assert_type(await samples.last(), Counter)
        assert_type(await execution.outcome(), Outcome)
        assert_type(await execution.criteria(), tuple[CriterionResult, ...])
        assert_type(await execution.artifacts(), tuple[Artifact, ...])
        assert_type(await execution.notes(), tuple[Note, ...])
        assert_type(await execution.statistics(Counter.value), Statistics[int])
        async for sample in samples.follow():
            assert_type(sample.value, Counter)
    await cycle.seal()
    assert_type(await cycle.evidence(), bytes)
    await client.close()


def evidence_surface() -> None:
    run = Evidence.open("capture.zip").executions[0]
    assert_type(run.outcome, Outcome)
    assert_type(run.criteria, tuple[CriterionResult, ...])
    assert_type(run.artifacts, tuple[Artifact, ...])
    assert_type(run.notes, tuple[Note, ...])
    assert_type(run.records(Confirmation).read(), list[RecordRow[Confirmation]])
    assert_type(run.samples(Counter).last(), Counter)
    assert_type(run.statistics(Counter.value), Statistics[int])


# === Private Functions === #

# === Entry Point === #


async def operation_surface(ctx: dokime_sdk.operations.Context, template: dokime_sdk.templates.Context) -> None:
    assert_type(await ctx.operation(Echo(confirmed=True)), Echoed)
    assert_type(await template.operation(Reset()), None)
    assert_type(await ctx.operation("example.measure", {"channel": 1}), dict[str, Any])
