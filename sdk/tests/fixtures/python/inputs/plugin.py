# SPDX-License-Identifier: Apache-2.0

"""Read the Selected Project in an Execution."""

# === Imports === #

import asyncio

from dokime_sdk import Plugin, Suite, TraceabilityEntry
from dokime_sdk.operations import Context as OperationContext
from dokime_sdk.templates import Context, File, Parameter, Parameters, TestTemplate, step

# === Classes === #


class Project(Parameters):
    project: Parameter[File] = Parameter(
        "Project File",
        default=File.asset("assets/project.xml"),
        media_types=("application/*",),
    )


class Required(Parameters):
    project: Parameter[File] = Parameter("Project File")


class Open(TestTemplate):
    identifier = "open"
    parameters: Project

    @step("Open Project")
    async def read(self, ctx: Context) -> None:
        project = self.parameters.project
        await ctx.artifact("observed.bin", project.path.read_bytes())


class Supply(TestTemplate):
    identifier = "supply"
    parameters: Required

    async def cleanup(self, ctx: Context) -> None:
        await ctx.artifact("cleanup.bin", b"cleanup")

    @step("Supply Project")
    async def supply(self, ctx: Context) -> None:
        await ctx.artifact(
            "observed.bin", self.parameters.project.path.read_bytes()
        )


class Projects(Suite):
    identifier = "projects"
    templates = (Open, Supply)


class Inputs(Plugin):
    identifier = "inputs"
    version = "1.0.0"
    suites = (Projects,)

    async def traceability(self, ctx: OperationContext) -> list[TraceabilityEntry]:
        return [TraceabilityEntry("Project", "reserved", identifier="project")]


# === Entry Point === #

if __name__ == "__main__":
    asyncio.run(Inputs().serve())
