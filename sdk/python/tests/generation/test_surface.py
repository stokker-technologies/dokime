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
from google.protobuf.wrappers_pb2 import Int64Value

# Local Imports
import dokime_sdk.operations
import dokime_sdk.templates
from dokime_sdk import Case, Client, Cycle, Execution, Gap, Outcome, Plugin, Progress, StreamRow, Suite
from dokime_sdk.operations import Context, Model, Request, Resource, Setting, Settings, StreamSubscription, Visibility, operation
from dokime_sdk.templates import LogMatch, Parameter, Parameters, Record, Source, TestTemplate, TextObserver, criterion, step

# Type Checking Imports

# === Public Exports === #

# === Constants === #

CONFIRMATION = Record(bool, identifier="confirmation")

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


class RemoteApi(Resource):
    async def open(self, ctx: Context) -> None:
        assert_type(ctx.settings(ConnectionSettings), ConnectionSettings)
        assert_type(ctx.settings(ConnectionSettings).api_address, str)
        assert_type(await ctx.secret("api_token"), str)


class ConfirmationParameters(Parameters):
    attempts = Parameter.integer("Attempts", default=1)


class DeviceLog(TextObserver):
    source = Source.host("/var/log/device.log")


class ConfirmationTestTemplate(TestTemplate):
    parameters = ConfirmationParameters
    records = (CONFIRMATION,)

    @step("Confirm")
    async def confirm(self, ctx: dokime_sdk.templates.Context) -> None:
        assert_type(await ctx.prompt("Continue?", choices=["Yes", "No"]), str)
        assert_type(ConfirmationParameters.attempts, Parameter[int])
        assert_type(ctx.parameters(ConfirmationParameters).attempts, int)
        await ctx.record(CONFIRMATION, True)
        assert_type(await ctx.records(CONFIRMATION, step=self.confirm).last(), bool)

    @criterion("Confirmed")
    async def confirmed(self, ctx: dokime_sdk.templates.Context) -> bool:
        return await ctx.records(CONFIRMATION, step=self.confirm).last()


class CaptureSuite(Suite):
    templates = (ConfirmationTestTemplate,)


class ExamplePlugin(Plugin):
    version = "1.0.0"
    suites = (CaptureSuite,)
    records = (CONFIRMATION,)


# === Public Functions === #


async def matches_surface(ctx: dokime_sdk.templates.Context) -> None:
    assert_type(await ctx.records(DeviceLog).last(), LogMatch)


async def subscription_surface(ctx: dokime_sdk.operations.Context, stream: dokime_sdk.templates.Stream[Int64Value]) -> None:
    assert_type(await ctx.resource(RemoteApi), RemoteApi)
    subscription = await ctx.subscribe(stream, max_item_bytes=4096)
    assert_type(subscription, StreamSubscription[Int64Value])
    async for item in subscription:
        assert_type(item, StreamRow[Int64Value] | Gap)
        if isinstance(item, Gap):
            assert_type(item.missed, int)
        else:
            assert_type(item.value, Int64Value)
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
    cases = await client.cases.materialize(ConfirmationTestTemplate)
    assert_type(cases, list[Case])
    for case in cases:
        execution = await cycle.execution(case)
        assert_type(execution, Execution)
        async for progress in execution.run():
            assert_type(progress, Progress)
        assert_type(await execution.seal(), Outcome)
        assert_type(await execution.evidence(), bytes)
        async for row in execution.records(CONFIRMATION).follow():
            assert_type(row.value, bool)
        samples = execution.samples("example.counter", row_type=Int64Value)
        assert_type(await samples.last(), Int64Value)
        async for sample in samples.follow():
            assert_type(sample.value, Int64Value)
    await cycle.seal()
    assert_type(await cycle.evidence(), bytes)
    await client.close()


# === Private Functions === #

# === Entry Point === #


async def operation_surface(ctx: dokime_sdk.operations.Context, template: dokime_sdk.templates.Context) -> None:
    assert_type(await ctx.operation(Echo(confirmed=True)), Echoed)
    assert_type(await template.operation(Reset()), None)
    assert_type(await ctx.operation("example.measure", {"channel": 1}), dict[str, Any])
