# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Captures Copy, Stream and Mirror Source Files; Text and Binary Observers Follow Them."""

# === Imports === #

# Standard Library Imports
from collections.abc import Callable
from typing import Any, cast
from unittest import IsolatedAsyncioTestCase
from unittest.mock import AsyncMock

# Third Party Imports
from google.protobuf.message import Message
from google.protobuf.timestamp_pb2 import Timestamp
from harmos import plugin
from harmos._generated.proto.host.v1.plugins.settings_pb2 import SettingsListRequest, SettingsListResponse
from harmos._generated.proto.plugin.v1.invocation_pb2 import Request

from dokime_sdk import Plugin, Suite
from dokime_sdk._generated.proto.host.v1.evidence.records_pb2 import (
    CapturedRecord,
    RecordsAppendRequest,
    RecordsAppendResponse,
    RecordsListRequest,
    RecordsListResponse,
)
from dokime_sdk._generated.proto.host.v1.files.captures_pb2 import (
    CapturesCopyRequest,
    CapturesCopyResponse,
    CapturesMirrorRequest,
    CapturesMirrorResponse,
    CapturesStopRequest,
    CapturesStopResponse,
    CapturesStreamRequest,
    CapturesStreamResponse,
)
from dokime_sdk._generated.proto.host.v1.files.follows_pb2 import (
    FollowedChunk,
    FollowsCloseRequest,
    FollowsCloseResponse,
    FollowsOpenRequest,
    FollowsOpenResponse,
    FollowsReadRequest,
    FollowsReadResponse,
)
from dokime_sdk._generated.proto.model.v1 import files_pb2

# Local Imports
from dokime_sdk._generated.proto.model.v1.execution_pb2 import TestCase
from dokime_sdk._generated.proto.model.v1.record_contracts_pb2 import RecordContracts
from dokime_sdk.operations import Context as ObserverContext
from dokime_sdk.templates import (
    BinaryObserver,
    Capture,
    CapturedArtifact,
    CaptureGap,
    CaptureGapReason,
    CaptureResult,
    Context,
    Field,
    LogMatch,
    Record,
    Source,
    Stream,
    TestTemplate,
    TextObserver,
    step,
)

# Type Checking Imports

# === Public Exports === #

# === Constants === #

LOGS = Source.host("/var/log/device", include=("*.log",))

# === Types === #

type Host = Callable[[Message], Message]
type Reads = list[list[tuple[str, bytes, files_pb2.CaptureGapReason | None]]]

# === Classes === #


class FileCapturesStory(IsolatedAsyncioTestCase):
    async def test_a_capture_started_in_one_step_stops_in_the_next(self) -> None:
        results: list[CaptureResult] = []
        captures: list[Capture] = []

        class SoakTestTemplate(TestTemplate):
            @step("Start")
            async def start(self, ctx: Context) -> None:
                results.append(await ctx.copy(Source.plugin("/etc/device/config.toml"), "config.toml"))
                captures.append(await ctx.stream(LOGS, "logs"))
                captures.append(await ctx.mirror(LOGS.newest(), "latest", interval_setting="poll_interval"))

            @step("Finish")
            async def finish(self, ctx: Context) -> None:
                results.append(await captures[0].stop())

        class SoakSuite(Suite):
            templates = (SoakTestTemplate,)

        class SoakPlugin(Plugin):
            version = "1.0.0"
            suites = (SoakSuite,)

        # Each Step Runs in Its Own Invocation Against the Same Fake Host.
        author = SoakPlugin()
        template = author._suites[0].templates[0]
        case = template.build({}).message
        origin = {"plugin_run": {"plugin": author.identifier, "template": template.identifier, "test_case": case}}
        handlers = {definition.id: (definition, handler) for definition, handler in author._plugin._registrations()[0]}
        replies: dict[type[Message], Message] = {
            CapturesCopyRequest: CapturesCopyResponse(
                artifacts=[{"artifact": "config.toml", "size_bytes": 12}],
                gaps=[{"path": "config.toml", "offset": 12, "reason": files_pb2.CAPTURE_GAP_REASON_VANISHED}],
            ),
            CapturesStreamRequest: CapturesStreamResponse(capture_id=7),
            SettingsListRequest: SettingsListResponse(value={"values": {"poll_interval": {"duration": {"nanos": 250_000_000}}}}),
            CapturesMirrorRequest: CapturesMirrorResponse(capture_id=8),
            CapturesStopRequest: CapturesStopResponse(
                artifacts=[{"artifact": "logs/a.log", "size_bytes": 40}],
                gaps=[{"path": "a.log", "offset": 32, "reason": files_pb2.CAPTURE_GAP_REASON_TRUNCATED}],
            ),
        }
        sent: list[list[Message]] = []
        for name in ("start", "finish"):
            transport, requests = _transport(lambda request: replies[type(request)], scope="execution")
            sent.append(requests)
            definition, handler = handlers[f"soak.soak.soak.{name}"]
            await handler(
                transport, cast(Any, definition.request)(execution="execution", test_case=case, origin=origin, step=definition.id)
            )

        # The Start Step Sends Each Source as Written; the Setting Replaces the Default Interval.
        self.assertEqual(
            sent[0],
            [
                CapturesCopyRequest(source=Source.plugin("/etc/device/config.toml").message, output="config.toml"),
                CapturesStreamRequest(source=LOGS.message, output="logs", interval_ms=1000),
                SettingsListRequest(),
                CapturesMirrorRequest(source=LOGS.newest().message, output="latest", interval_ms=250),
            ],
        )
        self.assertEqual(sent[1], [CapturesStopRequest(capture_id=7)])
        self.assertEqual(
            results,
            [
                CaptureResult((CapturedArtifact("config.toml", 12),), (CaptureGap("config.toml", 12, CaptureGapReason.VANISHED),)),
                CaptureResult((CapturedArtifact("logs/a.log", 40),), (CaptureGap("a.log", 32, CaptureGapReason.TRUNCATED),)),
            ],
        )


class FollowedFilesStory(IsolatedAsyncioTestCase):
    async def test_text_and_binary_observers_follow_their_sources_across_sampling_periods(self) -> None:
        seen: list[bytes] = []

        class DeviceLog(TextObserver):
            source = LOGS
            patterns = {
                "fault": r"FAULT (?P<code>\w+)(?: on (?P<unit>\w+))?",
                "boot": r"^Booting",
                "temperature": r"Temp (?P<value>.+)",
                "burst": r"^x+$",
            }

        class FrameBytes(Stream):
            identifier = "frames"
            count: Field[int] = Field("Bytes")

        class FrameSum(Stream):
            total: Field[int] = Field("Sum of Bytes")

        class Frames(BinaryObserver):
            streams = (FrameBytes, FrameSum)
            source = Source.plugin("/dev/device", include=("*.bin",)).newest()

            async def sample(self, ctx: ObserverContext, data: bytes) -> tuple[FrameBytes, FrameSum]:
                seen.append(data)
                return FrameBytes(count=len(data)), FrameSum(total=sum(data))

        class DevicePlugin(Plugin):
            version = "1.0.0"
            observers = (DeviceLog, Frames)

        # The Plugin Declares Only the Text Observer's Match Record.
        author = DevicePlugin()
        sections = author.declarations().sections
        contracts = RecordContracts.FromString(next(item.payload for item in sections if item.type == RecordContracts.DESCRIPTOR.full_name))
        self.assertEqual(
            [(item.metadata.identifier, item.message) for item in contracts.records], [("device.device_log.match", "dokime.sdk.LogMatch")]
        )
        streams = {definition.id: (definition, handler) for definition, handler, _ in author._plugin._registrations()[1]}

        # Lines Split per File; a Partial Line or Character Waits Until 1 MiB, and a Truncation Drops the Partial Line.
        reads: Reads = [
            [("a.log", b"Booting\r\nFAULT E1 on pump\nFAULT E", None), ("b.log", b"Temp 21 \xc2", None)],
            [("a.log", b"2\n", None), ("b.log", b"\xb0C\n", None)],
            [("a.log", b"FAULT E3", None)],
            [("a.log", b"FAULT E4\n", files_pb2.CAPTURE_GAP_REASON_TRUNCATED)],
            [("b.log", b"x" * (1 << 20), None)],
        ]
        follows = _Follows(reads)
        definition, sample = streams["device.device_log"]
        transport, requests = _transport(follows.reply)
        await cast(Any, definition.on_start)(transport)
        rows = [(await cast(Any, sample)(transport)).hits for _ in reads]
        self.assertEqual(rows, [2, 2, 0, 1, 1])
        self.assertEqual(
            [(item.pattern, item.file, item.line, item.groups) for item in follows.matches],
            [
                ("boot", "a.log", "Booting", {}),
                ("fault", "a.log", "FAULT E1 on pump", {"code": "E1", "unit": "pump"}),
                ("fault", "a.log", "FAULT E2", {"code": "E2"}),
                ("temperature", "b.log", "Temp 21 °C", {"value": "21 °C"}),
                ("fault", "a.log", "FAULT E4", {"code": "E4"}),
                ("burst", "b.log", "x" * (1 << 20), {}),
            ],
        )
        self.assertEqual(requests[0], FollowsOpenRequest(source=LOGS.message))
        self.assertEqual({item.kind for item in requests if isinstance(item, RecordsAppendRequest)}, {"device.device_log.match"})

        # Closing Cannot Reach the Host, So the Next Period's First Sample Closes the Old Follow.
        await cast(Any, definition.on_stop)(plugin.Context(Request(attempt=1), author.identifier, {}))
        requests.clear()
        await cast(Any, definition.on_start)(transport)
        await cast(Any, sample)(transport)
        self.assertEqual(
            requests[:3], [FollowsCloseRequest(follow_id=1), FollowsOpenRequest(source=LOGS.message), FollowsReadRequest(follow_id=2)]
        )

        # A Binary Observer Receives Its One File's New Bytes; Several Files Are Refused at Plugin Start.
        definition, sample = list(streams.values())[-1]
        transport, _ = _transport(_Follows([[("frame.bin", b"\x01\x02\x03", None)]]).reply)
        await cast(Any, definition.on_start)(transport)
        self.assertEqual(
            await cast(Any, sample)(transport),
            [("device.frames", FrameBytes(count=3)._encode()), ("device.frame_sum", FrameSum(total=6)._encode())],
        )
        self.assertEqual(seen, [b"\x01\x02\x03"])
        for several in (
            Source.plugin("/dev/device", include=("*.bin",)),
            Source.plugin("/dev/device", include=("*.bin", "*.dat")).newest(),
        ):
            Frames.source = several
            with self.assertRaisesRegex(ValueError, "One File, a Path Without Includes"):
                DevicePlugin()

    async def test_records_of_a_text_observer_are_its_matches(self) -> None:
        class DeviceLog(TextObserver):
            source = LOGS
            patterns = {"fault": r"FAULT"}

        class Voltage(Record):
            volts: Field[float] = Field("Voltage", unit="V")

        class SoakTestTemplate(TestTemplate):
            observers = (DeviceLog,)

        class SoakSuite(Suite):
            templates = (SoakTestTemplate,)

        class SoakPlugin(Plugin):
            version = "1.0.0"
            suites = (SoakSuite,)

        match = DeviceLog.matches(pattern="fault", file="a.log", line="FAULT", groups={})

        def reply(request: Message) -> Message:
            assert isinstance(request, RecordsListRequest)
            row = CapturedRecord(
                record_type=request.record_type, scope={"execution_id": "execution"}, payload=match._encode().SerializeToString()
            )
            return RecordsListResponse(last=row, count=1)

        author = SoakPlugin()
        transport, requests = _transport(reply, scope="execution")
        ctx = Context(transport, author, author._suites[0].templates[0], TestCase())
        self.assertEqual(await ctx.records(DeviceLog.matches).last(), match)
        self.assertEqual([cast(Any, request).record_type for request in requests], ["soak.device_log.match"])
        with self.assertRaisesRegex(ValueError, "Select Record Voltage: List It"):
            ctx.records(Voltage)


class _Follows:
    """A Fake Host Serving Follows From Scripted Reads and Keeping Each Match Record Written."""

    def __init__(self, reads: Reads) -> None:
        self.reads = iter(reads)
        self.follows = 0
        self.matches: list[LogMatch] = []

    def reply(self, request: Message) -> Message:
        if isinstance(request, FollowsOpenRequest):
            self.follows += 1
            return FollowsOpenResponse(follow_id=self.follows)
        if isinstance(request, FollowsReadRequest):
            chunks = [FollowedChunk(path=path, data=data, change=change) for path, data, change in next(self.reads, [])]
            return FollowsReadResponse(chunks=chunks)
        if isinstance(request, FollowsCloseRequest):
            return FollowsCloseResponse()
        assert isinstance(request, RecordsAppendRequest)
        self.matches.append(LogMatch._decode(LogMatch._message().FromString(request.payload)))
        return RecordsAppendResponse(ordinal=len(self.matches))


# === Public Functions === #

# === Private Functions === #


def _transport(host: Host, *, scope: str = "") -> tuple[plugin.Context, list[Message]]:
    requests: list[Message] = []

    async def call(operation: object, request: Message, *, policy: object = None) -> Message:
        requests.append(request)
        return host(request)

    transport = plugin.Context(Request(scope=scope, attempt=1), "device", {})
    transport._call = AsyncMock(side_effect=call)
    transport.now = AsyncMock(return_value=Timestamp(seconds=1))
    return transport, requests


# === Entry Point === #
