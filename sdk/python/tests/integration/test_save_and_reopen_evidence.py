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
from datetime import UTC, datetime, timedelta
from enum import StrEnum
from importlib.util import module_from_spec, spec_from_file_location
from pathlib import Path
from shutil import rmtree
from tempfile import mkdtemp
from unittest import IsolatedAsyncioTestCase
from zipfile import ZipFile

# Third Party Imports
# Local Imports
from dokime_sdk import CriterionStatus, Evidence, Plugin, ResultStatus, Suite, operations
from dokime_sdk.templates import (
    Check,
    Context,
    Field,
    Observer,
    Parameter,
    Parameters,
    Record,
    Stream,
    TestTemplate,
    criterion,
    step,
)

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class Reading(Record):
    identifier = "example.reading"
    channel: Field[str] = Field("Channel")
    level: Field[float] = Field("Level", unit="V")
    note: Field[str | None] = Field("Note", default=None)
    serial: Field[int] = Field("Serial")
    raw: Field[bytes] = Field("Raw")
    ceiling: Field[float] = Field("Ceiling")


class Flag(Record):
    identifier = "example.flag"
    value: Field[bool] = Field("Flag")


class Point(operations.Model):
    x: int


class Mode(StrEnum):
    HOLD = "hold"


class Level(Stream):
    value: Field[float] = Field("Level")
    ticks: Field[int] = Field("Ticks")
    point: Field[Point] = Field("Point")
    mode: Field[Mode] = Field("Mode")
    at: Field[datetime] = Field("At")
    held: Field[timedelta] = Field("Held")
    drift: Field[float | None] = Field("Drift", default=None)


class LevelObserver(Observer):
    streams = (Level,)
    interval = 0.01

    def __init__(self) -> None:
        self.level = 0.0

    async def sample(self, ctx: operations.Context) -> Level:
        self.level += 0.5
        return Level(
            value=self.level,
            ticks=2**62 + int(self.level * 2),
            point=Point(x=3),
            mode=Mode.HOLD,
            at=datetime(2026, 1, 2, tzinfo=UTC),
            held=timedelta(seconds=1.5),
        )


class CaptureParameters(Parameters):
    supply: Parameter[float] = Parameter("Supply", default=12.0, unit="V")
    label: Parameter[str] = Parameter("Label", default="Bench")


class CaptureTestTemplate(TestTemplate):
    parameters: CaptureParameters
    observers = (LevelObserver,)
    records = (Reading, Flag)

    @step("Capture")
    async def capture(self, ctx: Context) -> None:
        await ctx.record(Reading(channel="inlet", level=1.5, serial=2**62 + 1, raw=b"\x00\xff", ceiling=float("inf")))
        await ctx.record(Flag(value=True))
        await ctx.artifact("setup/bench.png", b"photo", caption="Bench Setup")
        await ctx.note("Fixture Reseated")
        await ctx.sleep(0.05)

    @criterion("Captured")
    async def captured(self, ctx: Context) -> bool:
        return (await ctx.records(Flag).last()).value

    @criterion("Level")
    async def level(self, ctx: Context) -> Check:
        return Check("Inlet", (await ctx.records(Reading).last()).level, max=2.0, unit="V")


class CaptureSuite(Suite):
    templates = (CaptureTestTemplate,)


class ExamplePlugin(Plugin):
    identifier = "example"
    version = "1.0.0"
    suites = (CaptureSuite,)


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
        cases = await client.cases.create(CaptureTestTemplate)
        execution = await cycle.execution(cases[0])
        async for progress in execution.run():
            pass
        outcome = await execution.seal()
        self.assertEqual(outcome.status, ResultStatus.PASSED, outcome)
        await cycle.seal()
        saved = directory / "evidence.zip"
        saved.write_bytes(await cycle.evidence())

        # Read the Live Rows the Saved Copy Must Match
        readings = await execution.records(Reading).read()
        levels = await execution.samples(Level).read()
        frame = await execution.samples(Level).to_polars()

        # Reopen the Saved Zip: Its One Execution Names the Frozen Records and Streams the Live One Lists
        (zipped,) = Evidence.open(saved).executions
        self.assertEqual(zipped.identifier, execution.identifier)
        self.assertCountEqual(zipped.record_types, ["example.reading", "example.flag"])
        self.assertEqual(zipped.streams, ("example.level",))
        self.assertEqual((execution.record_types, execution.streams), (zipped.record_types, zipped.streams))

        # The Result Itself Has the Same Values, Awaited Live and Plain Once Saved
        self.assertEqual(zipped.outcome, outcome)
        self.assertEqual(await execution.outcome(), outcome)
        self.assertEqual(zipped.parameters, {"supply": 12.0, "label": "Bench"})
        self.assertEqual(await execution.parameters(), zipped.parameters)
        self.assertEqual(await execution.criteria(), zipped.criteria)
        captured, level = zipped.criteria
        self.assertEqual((captured.label, captured.status, captured.checks), ("Captured", CriterionStatus.PASSED, ()))
        (check,) = level.checks
        self.assertEqual((check.label, check.value, check.max, check.unit, check.passed), ("Inlet", 1.5, 2.0, "V", True))
        (attached,) = zipped.artifacts
        assert attached.path is not None
        self.assertEqual((attached.name, attached.caption, attached.path.read_bytes()), ("setup/bench.png", "Bench Setup", b"photo"))
        self.assertEqual(await execution.artifacts(), (replace(attached, path=None),))
        self.assertEqual([note.text for note in zipped.notes], ["Fixture Reseated"])
        self.assertEqual(await execution.notes(), zipped.notes)

        # Records Read as the Host Serves Them, as Their Class or as the Same Dictionaries
        self.assertEqual(zipped.records(Reading).read(), readings)
        self.assertEqual(zipped.records(Reading, step="capture").read(), readings)
        plain = zipped.records("example.reading").last()
        self.assertEqual((plain["note"], plain["serial"], plain["raw"], plain["ceiling"]), (None, 2**62 + 1, b"\x00\xff", float("inf")))
        self.assertEqual(await execution.records("example.reading").last(), plain)
        flags = zipped.records("example.flag")
        self.assertEqual(flags.count(), 1)
        self.assertEqual(flags.last(), {"value": True})

        # Samples Read as the Host Serves Them, and Their Frame Matches the Live Frame
        self.assertGreater(len(levels), 1)
        self.assertEqual(zipped.samples(Level).read(), levels)
        samples = zipped.samples("example.level")
        rows = samples.read()
        self.assertEqual(await execution.samples("example.level").read(), rows)
        self.assertEqual(samples.read(limit=2), rows[:2])
        self.assertEqual(await execution.samples("example.level").read(limit=2), rows[:2])
        self.assertEqual((samples.count(), await execution.samples(Level).count()), (len(levels), len(levels)))
        stated = {
            "value": levels[-1].value.value,
            "ticks": levels[-1].value.ticks,
            "point": {"x": 3},
            "mode": "hold",
            "at": {"seconds": 1767312000, "nanos": 0},
            "held": {"seconds": 1, "nanos": 500_000_000},
            "drift": None,
        }
        self.assertEqual(samples.last(), stated)
        self.assertTrue(zipped.samples(Level).to_polars().equals(frame))

        # A Step or a Time Window Selects the Same Samples
        end = datetime.fromtimestamp(levels[0].timestamp_ns // 10**9 + 1, UTC)
        for offline, live in (
            (zipped.samples(Level, step="capture"), execution.samples(Level, step="capture")),
            (zipped.samples(Level, between=(None, end)), execution.samples(Level, between=(None, end))),
        ):
            self.assertEqual(offline.read(), await live.read())
            self.assertEqual(offline.count(), await live.count())

        # Both Summarize a Field Alike: a Whole Number's Total Stays Exact Past 64 Bits
        ticks = zipped.statistics(Level.ticks)
        self.assertEqual(ticks.sum, sum(row.value.ticks for row in levels))
        for field in (Level.value, Level.ticks):
            for step_name in (None, "capture"):
                live, kept = await execution.statistics(field, step=step_name), zipped.statistics(field, step=step_name)
                for name in ("count", "min", "max", "first", "last", "sum"):
                    self.assertEqual(getattr(live, name), getattr(kept, name), name)
                for name in ("mean", "stddev", "median", "p05", "p95", "p99"):
                    self.assertAlmostEqual(
                        getattr(live, name) / (getattr(kept, name) or 1.0), 1.0 if getattr(kept, name) else 0.0, msg=name
                    )
        with self.assertRaisesRegex(ValueError, "example.level.drift Has No Values"):
            zipped.statistics(Level.drift)

        # Unknown Selectors Are Refused
        with self.assertRaises(ValueError):
            zipped.records("example.missing")
        with self.assertRaises(ValueError):
            zipped.samples("example.level", fields=["missing"]).read()
        with self.assertRaisesRegex(ValueError, "Select One This Execution Declared: example.capture.capture"):
            zipped.records(Reading, step="missing")

        # Reopen the Extracted Folder: It Reads the Same Rows and Frame
        extracted = directory / "extracted"
        archive = ZipFile(saved)
        archive.extractall(extracted)
        archive.close()
        (folder,) = Evidence.open(extracted).executions
        self.assertEqual(folder.records("example.reading", row_type=Reading).read(), readings)
        self.assertEqual(folder.samples("example.level").read(), rows)
        self.assertTrue(
            folder.samples("example.level", fields=["value"]).to_polars().equals(frame.select("sequence", "timestamp", "value"))
        )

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
