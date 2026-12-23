# ***
#
# Starter Project
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Ask the Operator to Confirm and Record the Answer."""

# === Imports === #

# Standard Library Imports
import logging

# Third Party Imports
from dokime_sdk import operations
from dokime_sdk.templates import Context, Document, Field, Observer, Record, Records, Section, Stream, TestTemplate, criterion, step

# Local Imports
from starter_project.plugin.operations.echo import Echo

# Type Checking Imports

# === Public Exports === #

# === Constants === #

log = logging.getLogger(__name__)

CONFIRMATION_SECTION = Section("Confirmation", cards=[Records()])
REPORT = Document("Confirmation Report", sections=[CONFIRMATION_SECTION])

# === Types === #

# === Classes === #


class Confirmation(Record):
    confirmed: Field[bool] = Field("Confirmed")


class Temperature(Stream):
    ambient: Field[float] = Field("Ambient Temperature", unit="°C")


class TemperatureObserver(Observer):
    streams = (Temperature,)
    interval = 0.1

    async def sample(self, ctx: operations.Context) -> Temperature:
        return Temperature(ambient=21.5)


class ConfirmationTestTemplate(TestTemplate):
    observers = (TemperatureObserver,)
    records = (Confirmation,)
    execution_document = REPORT
    cycle_document = REPORT

    @step("Confirm")
    async def confirm(self, ctx: Context) -> None:
        answer = await ctx.prompt("Continue?", choices=["Yes", "No"])
        log.info("Operator Answered %s", answer)
        reply = await ctx.operation(Echo(confirmed=answer == "Yes"))
        await ctx.record(Confirmation(confirmed=reply.confirmed))

    @criterion("Confirmed")
    async def confirmed(self, ctx: Context) -> bool:
        confirmation = await ctx.records(Confirmation, step=self.confirm).last()
        return confirmation.confirmed


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
