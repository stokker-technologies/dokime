# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""A Script Saves Sealed Evidence, Then Reads It Offline as a Zip and as an Extracted Folder."""

# === Imports === #

# Standard Library Imports
from dataclasses import replace
from importlib.util import module_from_spec, spec_from_file_location
from pathlib import Path
from shutil import rmtree
from tempfile import mkdtemp
from unittest import IsolatedAsyncioTestCase
from zipfile import ZipFile

# Third Party Imports
# Local Imports
from dokime_sdk import Evidence, Plugin, ResultStatus, Suite, operations
from dokime_sdk.operations import Model
from dokime_sdk.templates import Context, Observer, TestTemplate, criterion, record, step

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class Reading(Model):
    channel: str
    level: float
    note: str | None = None


READING = record(Reading, identifier="example.reading")
FLAG = record(bool, identifier="example.flag")


class Level(Observer[float]):
    identifier = "level"
    label = "Level"
    row = float
    interval_ms = 10

    def __init__(self) -> None:
        self.level = 0.0

    def sample(self, ctx: operations.Context) -> float:
        self.level += 0.5
        return self.level


class CaptureTestTemplate(TestTemplate):
    records = (READING, FLAG)
    streams = (Level,)

    @step("Capture")
    async def capture(self, ctx: Context) -> None:
        await ctx.record(READING, Reading(channel="inlet", level=1.5))
        await ctx.record(FLAG, True)
        await ctx.sleep(0.05)

    @criterion("Captured")
    async def captured(self, ctx: Context) -> bool:
        return await ctx.records(FLAG).last()


class CaptureSuite(Suite):
    templates = (CaptureTestTemplate,)


class ExamplePlugin(Plugin):
    identifier = "example"
    version = "1.0.0"
    suites = (CaptureSuite,)
    records = (READING, FLAG)
    observers = (Level,)


class SaveAndReopenEvidenceStory(IsolatedAsyncioTestCase):
    async def test_save_and_reopen_evidence(self) -> None:
        specification = spec_from_file_location("evidence_host", Path(__file__).resolve().parents[1] / "support/host.py")
        assert specification is not None and specification.loader is not None
        module = module_from_spec(specification)
        specification.loader.exec_module(module)
        host = await module.Host.start(self)
        client = host.client
        directory = Path(mkdtemp(prefix="dokime-saved-evidence-"))
        self.addCleanup(rmtree, directory)

        # Run, Seal and Save One Execution
        await client.plugins.register(ExamplePlugin())
        cycle = await client.cycle(label="Saved Evidence")
        cases = await client.cases.materialize(CaptureTestTemplate)
        execution = await cycle.execution(cases[0])
        async for progress in execution.run():
            pass
        self.assertEqual((await execution.seal()).status, ResultStatus.PASSED)
        await cycle.seal()
        saved = directory / "evidence.zip"
        saved.write_bytes(await cycle.evidence())

        # Read the Live Rows the Saved Copy Must Match
        readings = await execution.records(READING).read()
        levels = await execution.samples("example.level", row_type=float).collect()
        frame = await execution.samples("example.level", fields=["value"]).to_polars()

        # Reopen the Saved Zip: Its One Execution Names the Frozen Records and Streams the Live One Lists
        (zipped,) = Evidence.open(saved).executions
        self.assertEqual(zipped.identifier, execution.identifier)
        self.assertCountEqual(zipped.record_types, ["example.reading", "example.flag"])
        self.assertEqual(zipped.streams, ("example.level",))
        self.assertEqual((execution.record_types, execution.streams), (zipped.record_types, zipped.streams))

        # Records Read as the Host Serves Them, Validated Into a Model or as JSON
        self.assertEqual(zipped.records("example.reading", row_type=Reading).read(), readings)
        flags = zipped.records("example.flag")
        self.assertEqual(flags.count(), 1)
        self.assertEqual(flags.last(), {"value": True})

        # Samples Read as the Host Serves Them, and Their Frame Matches the Live Frame
        samples = zipped.samples("example.level")
        rows = samples.read()
        self.assertGreater(len(levels), 1)
        self.assertEqual([replace(row, value=None) for row in rows], [replace(row, value=None) for row in levels])
        self.assertEqual([row.value for row in rows], [{"value": row.value} for row in levels])
        self.assertEqual(samples.read(limit=2), rows[:2])
        self.assertEqual(samples.count(), len(levels))
        self.assertEqual(samples.last(), {"value": levels[-1].value})
        self.assertTrue(zipped.samples("example.level", fields=["value"]).to_polars().equals(frame))

        # Unknown Selectors Are Refused
        with self.assertRaises(ValueError):
            zipped.records("example.missing")
        with self.assertRaises(ValueError):
            zipped.samples("example.level", fields=["missing"]).read()

        # Reopen the Extracted Folder: It Reads the Same Rows and Frame
        extracted = directory / "extracted"
        archive = ZipFile(saved)
        archive.extractall(extracted)
        archive.close()
        (folder,) = Evidence.open(extracted).executions
        self.assertEqual(folder.records("example.reading", row_type=Reading).read(), readings)
        self.assertEqual(folder.samples("example.level").read(), rows)
        self.assertTrue(folder.samples("example.level", fields=["value"]).to_polars().equals(frame))

        # An Execution Archive Holds Its One Execution at the Root
        single = directory / "execution.zip"
        single.write_bytes(await execution.evidence())
        (alone,) = Evidence.open(single).executions
        self.assertEqual(alone.records("example.reading", row_type=Reading).read(), readings)

        # Opening Checks Structure Only; verify() Hashes, So a Changed Member Fails There and a Missing One Fails to Open
        Evidence.open(extracted).verify()
        changed = next(extracted.glob("executions/*/telemetry/*.arrow"))
        changed.write_bytes(changed.read_bytes() + b"\n")
        reopened = Evidence.open(extracted)
        with self.assertRaises(ValueError):
            reopened.verify()
        changed.unlink()
        with self.assertRaises(ValueError):
            Evidence.open(extracted)


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
