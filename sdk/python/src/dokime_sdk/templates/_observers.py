# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Observers That Follow Source Files: Complete Text Lines Matched Against Named Patterns, or Raw Bytes."""

# === Imports === #

# Standard Library Imports
import codecs
import re
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from typing import TYPE_CHECKING, ClassVar

# Third Party Imports
# Local Imports
from .. import operations
from .._authoring import Observer
from .._generated.proto.host.v1.files.follows_pb2 import FollowedChunk
from .._generated.proto.model.v1.files_pb2 import CAPTURE_GAP_REASON_REPLACED, CAPTURE_GAP_REASON_TRUNCATED
from .._names import build_identifier, build_label
from .._rows import Field, Record, Stream
from ._captures import Source

# Type Checking Imports
if TYPE_CHECKING:
    from .._plugin import Plugin

# === Public Exports === #

# === Constants === #

# An Unfinished Line Is Emitted Once It Holds This Many Bytes, So a File Without Newlines Never Stalls.
_LINE_LIMIT_BYTES = 1 << 20

# === Types === #

# === Classes === #


@dataclass(frozen=True)
class Line:
    path: str
    text: str


class LogMatch(Record, package="dokime.sdk"):
    """One Pattern Hit: the Pattern's Name, the File and Line It Matched, and the Named Groups That Took Part."""

    pattern: Field[str] = Field("Pattern")
    file: Field[str] = Field("File")
    line: Field[str] = Field("Line")
    groups: Field[dict[str, str]] = Field("Groups")


class LogHits(Stream, package="dokime.sdk"):
    """What a Text Observer Samples Unless It Lists a Stream of Its Own."""

    hits: Field[int] = Field("Matches")


class _Follower(Observer):
    """Opens a Host Follow on the First Sample, Then Reads the Bytes the Source Gained on Each Sample."""

    source: ClassVar[Source]
    _follow: int | None = None
    _owner: "Plugin | None" = None

    async def _chunks(self, ctx: operations.Context) -> list[FollowedChunk]:
        follows = ctx._host.files.follows
        # A Closing Observer Cannot Reach the Host, So the Next Sample Closes the Follows It Left Behind.
        retired = ctx.plugin._retired_follows
        while retired:
            await follows.close(retired.pop())
        if self._follow is None:
            self._follow, self._owner = await follows.open(self.source.message), ctx.plugin
        return await follows.read(self._follow)

    async def close(self) -> None:
        if self._follow is not None and self._owner is not None:
            self._owner._retired_follows.append(self._follow)
        self._follow = self._owner = None


class TextObserver(_Follower):
    """Splits the Source's New Bytes Into Complete Lines and Writes One Record to `matches` per Pattern Hit.

    A class that lists streams of its own writes `async def sample(self, ctx, lines)` and returns their rows.
    """

    identifier: ClassVar[str] = ""
    label: ClassVar[str] = ""
    patterns: ClassVar[Mapping[str, str]] = {}
    encoding: ClassVar[str] = "utf-8"
    stream: ClassVar[type[LogHits]]
    """The Hits It Samples: Read Them With `ctx.samples(DeviceLog.stream)`; a Class That Lists Streams of Its Own Samples None."""
    matches: ClassVar[type[LogMatch]]
    """The Matches This Observer Writes: Read Them With `ctx.records(DeviceLog.matches)`."""
    _compiled: ClassVar[tuple[tuple[str, re.Pattern[str]], ...]] = ()
    # Each File Keeps Its Incremental Decoder and the Partial Line After Its Last Newline.
    _files: dict[str, tuple[codecs.IncrementalDecoder, str]] | None = None

    def __init_subclass__(cls) -> None:
        super().__init_subclass__()
        codecs.lookup(cls.encoding)
        cls._compiled = tuple((name, re.compile(pattern)) for name, pattern in cls.patterns.items())
        if "identifier" not in vars(cls):
            cls.identifier = build_identifier(cls.__name__)
        if "label" not in vars(cls):
            cls.label = build_label(cls.__name__)
        cls.matches = LogMatch.named(f"{cls.label} Match", identifier=f"{cls.identifier}.match")
        cls.records = (cls.matches, *vars(cls).get("records", ()))
        cls.stream = LogHits.named(cls.label, identifier=cls.identifier)
        if "streams" not in vars(cls):
            cls.streams = (cls.stream,)

    @classmethod
    def _windowed(cls) -> bool:
        return False

    async def _sample(self, ctx: operations.Context, *arguments: object) -> object:
        chunks = await self._chunks(ctx)
        files = self._files = {} if self._files is None else self._files
        lines: list[Line] = []
        for chunk in chunks:
            decoder, partial = files.get(chunk.path, (None, ""))
            if decoder is None or chunk.HasField("change") and chunk.change in (CAPTURE_GAP_REASON_TRUNCATED, CAPTURE_GAP_REASON_REPLACED):
                decoder, partial = codecs.getincrementaldecoder(self.encoding)(errors="replace"), ""
            *complete, partial = (partial + decoder.decode(chunk.data)).split("\n")
            lines.extend(Line(chunk.path, text.removesuffix("\r")) for text in complete)
            if len(partial.encode(self.encoding, errors="replace")) >= _LINE_LIMIT_BYTES:
                lines.append(Line(chunk.path, partial))
                partial = ""
            files[chunk.path] = (decoder, partial)
        return await self.sample(ctx, lines)

    async def sample(self, ctx: operations.Context, lines: list[Line]) -> Stream | Sequence[Stream]:
        hits = 0
        for line in lines:
            for name, pattern in self._compiled:
                found = pattern.search(line.text)
                if found is None:
                    continue
                groups = {key: value for key, value in found.groupdict().items() if value is not None}
                await ctx.record(self.matches(pattern=name, file=line.path, line=line.text, groups=groups))
                hits += 1
        stream, *others = self.streams
        if others or not issubclass(stream, LogHits):
            raise TypeError(f"Sample {type(self).__name__}: Write async def sample(self, ctx, lines) Returning {stream.__name__}")
        return stream(hits=hits)


class BinaryObserver(_Follower):
    """Hands the Bytes Every Selected File Gained Since the Previous Sample, Joined in File Order, to `sample(self, ctx, data)`."""

    @classmethod
    def _windowed(cls) -> bool:
        return False

    async def _sample(self, ctx: operations.Context, *arguments: object) -> object:
        return await self.sample(ctx, b"".join(chunk.data for chunk in await self._chunks(ctx)))

    async def sample(self, ctx: operations.Context, data: bytes) -> Stream | Sequence[Stream]:
        raise NotImplementedError("Declare Binary Observer: Implement sample(ctx, data)")


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
