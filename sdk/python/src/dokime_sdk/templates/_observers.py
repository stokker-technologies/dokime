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
from collections.abc import Mapping
from dataclasses import dataclass
from typing import TYPE_CHECKING, ClassVar

# Third Party Imports
# Local Imports
from .. import operations
from .._authoring import Observer
from .._generated.proto.host.v1.files.follows_pb2 import FollowedChunk
from .._generated.proto.model.v1.files_pb2 import CAPTURE_GAP_REASON_REPLACED, CAPTURE_GAP_REASON_TRUNCATED
from .._payloads import Model, Payload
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


class LogMatch(Model, package="dokime.sdk"):
    """One Pattern Hit: the Pattern's Name, the File and Line It Matched, and the Named Groups That Took Part."""

    pattern: str
    file: str
    line: str
    groups: dict[str, str]


class _Follower[T: Payload](Observer[T]):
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


class TextObserver(_Follower[int]):
    """Splits the Source's New Bytes Into Complete Lines and Writes One `<observer>.match` Record per Pattern Hit."""

    row = int
    patterns: ClassVar[Mapping[str, str]] = {}
    encoding: ClassVar[str] = "utf-8"
    _compiled: ClassVar[tuple[tuple[str, re.Pattern[str]], ...]] = ()
    # Each File Keeps Its Incremental Decoder and the Partial Line After Its Last Newline.
    _files: dict[str, tuple[codecs.IncrementalDecoder, str]] | None = None

    def __init_subclass__(cls) -> None:
        super().__init_subclass__()
        codecs.lookup(cls.encoding)
        cls._compiled = tuple((name, re.compile(pattern)) for name, pattern in cls.patterns.items())

    async def _sample(self, ctx: operations.Context, *arguments: object) -> int:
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

    async def sample(self, ctx: operations.Context, lines: list[Line]) -> int:
        hits = 0
        for line in lines:
            for name, pattern in self._compiled:
                found = pattern.search(line.text)
                if found is None:
                    continue
                groups = {key: value for key, value in found.groupdict().items() if value is not None}
                await ctx.record(ctx.plugin._matches[type(self)], LogMatch(pattern=name, file=line.path, line=line.text, groups=groups))
                hits += 1
        return hits


class BinaryObserver[T: Payload = float](_Follower[T]):
    """Hands the Bytes Every Selected File Gained Since the Previous Sample, Joined in File Order, to `sample`."""

    async def _sample(self, ctx: operations.Context, *arguments: object) -> T:
        return await self.sample(ctx, b"".join(chunk.data for chunk in await self._chunks(ctx)))

    async def sample(self, ctx: operations.Context, data: bytes) -> T:
        raise NotImplementedError("Declare Binary Observer: Implement sample(ctx, data)")


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
