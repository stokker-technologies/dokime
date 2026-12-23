# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Evidence Queries Read at a Frozen Cut or Followed Live"""

# === Imports === #

# Standard Library Imports
from collections.abc import AsyncGenerator, AsyncIterator, Awaitable, Callable, Sequence
from datetime import datetime
from functools import partial
from types import MappingProxyType
from typing import TYPE_CHECKING, Any, ClassVar, Protocol, TypeVar, cast

# Third Party Imports
from google.protobuf.message import DecodeError
from google.protobuf.timestamp_pb2 import Timestamp
from harmos import PageRequest, ReadCut

# Local Imports
from ._authoring import frozen_step
from ._expressions import Expression, reference
from ._generated.proto.host.v1.evidence.records_pb2 import (
    CapturedRecord,
    CapturedRecordSelection,
    RecordsListResponse,
)
from ._generated.proto.host.v1.evidence.samples_pb2 import SamplesListResponse, TelemetrySample
from ._generated.proto.host.v1.executions_pb2 import EXECUTION_STATE_OPEN
from ._generated.proto.model.v1.evidence_pb2 import EvidenceScope, Window
from ._results import decoder, frame_columns, saved_name, selected_fields
from ._rows import Record, Stream, _Row
from ._transport import call, empty, invalid, reopen
from ._values import RecordRow, SampleRow

# Type Checking Imports
if TYPE_CHECKING:
    import polars

    from ._client import Execution
    from .templates._context import Context

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class RecordsReader(Protocol):
    async def list(
        self,
        record_type: str,
        versions: list[int],
        between: Window,
        selection: CapturedRecordSelection,
        latest: bool,
        *,
        at: ReadCut | None = None,
        page: PageRequest | None = None,
    ) -> RecordsListResponse: ...


class _Decoder:
    """Reads One Name's Rows, Matching Their Frozen Fields Against the Class Once, on the First Row."""

    def __init__(self, execution: "Execution", name: str, row_type: type[_Row] | None) -> None:
        self._execution = execution
        self._name = name
        self._row_type = row_type
        self._read: Callable[[bytes], object] | None = None

    async def __call__(self, payload: bytes) -> object:
        execution = self._execution
        try:
            if self._read is None:
                if not execution._detail.HasField("schemas"):
                    await execution.refresh()
                message = await execution._client._schemas.message(execution._client._transport, execution._detail, self._name)
                self._read = decoder(self._name, message, self._row_type)
            return self._read(payload)
        except ValueError as error:
            raise invalid("evidence.decode", str(error)) from error


class RecordsQuery[T]:
    __type_params__: ClassVar[tuple[TypeVar, ...]]

    def __init__(
        self,
        name: str,
        execution: str,
        reader: RecordsReader,
        decoder: Callable[[bytes], Awaitable[T]],
        *,
        step: str = "",
        live: "Execution | None" = None,
    ) -> None:
        self._name = name
        self._execution = execution
        self._reader = reader
        self._decoder = decoder
        self._step = step
        # A Client Execution Binds Frozen Schemas and Follows Live Rows; a Plugin's Context Query Reads Frozen Cuts Only.
        self._live = live
        self._at: ReadCut | None = None

    @classmethod
    def _for_execution(
        cls,
        execution: "Execution",
        declaration: type[Record] | str,
        *,
        step: str | None = None,
        row_type: type[Record] | None = None,
    ) -> "RecordsQuery[T]":
        name, row = _selector(execution, declaration, row_type)

        decode = cast(Callable[[bytes], Awaitable[T]], _Decoder(execution, name, row))
        reader = execution._client._transport.evidence.records
        return cls(name, execution.identifier, reader, decode, step=step_name(execution, step), live=execution)

    @classmethod
    def _for_context(cls, context: "Context", declaration: type[Record], *, step: str = "") -> "RecordsQuery[T]":
        name = context._resolve(declaration)

        async def decode(payload: bytes) -> T:
            try:
                return cast(T, declaration._decode(declaration._message().FromString(payload)))
            except (DecodeError, ValueError) as error:
                raise invalid("evidence.decode", str(error)) from error

        return cls(name, context.execution, context._host.evidence.records, decode, step=step)

    def _selection(self) -> CapturedRecordSelection:
        return CapturedRecordSelection(scope=EvidenceScope(execution_id=self._execution, step_id=self._step or None))

    async def _page(self, cursor: PageRequest) -> RecordsListResponse:
        if self._live is not None:
            await _prepare(self._live, self._name)
        reply = await call(
            "evidence.records.list",
            self._reader.list(
                self._name,
                [],
                Window(),
                self._selection(),
                False,
                at=self._at,
                page=cursor,
            ),
        )
        if self._at is None:
            self._at = reply.resolved_at
        elif self._at != reply.resolved_at:
            raise invalid("evidence.records.list", "The Evidence Read Cut Changed")
        return reply

    async def _decode(self, row: CapturedRecord, operation: str = "evidence.records.list") -> RecordRow[T]:
        if row.record_type != self._name or row.scope.execution_id != self._execution:
            raise invalid(operation, "The Host Returned a Record Outside the Selected Execution or Type")
        value = await self._decoder(row.payload)
        return RecordRow(
            row.record_id,
            row.sequence,
            _nanoseconds(row.timestamp),
            _nanoseconds(row.received_at),
            row.record_type,
            row.schema_version,
            row.source,
            value,
        )

    async def pages(self, *, page_size: int = 0) -> AsyncIterator[list[RecordRow[T]]]:
        _page_size(page_size)
        cursor = PageRequest(page_size=page_size)
        tokens: set[str] = set()
        while True:
            reply = await self._page(cursor)
            yield [await self._decode(row) for row in reply.records]
            if not reply.next_page_token:
                return
            _advance(cursor, reply.next_page_token, tokens)

    async def read(self, *, limit: int = 0) -> list[RecordRow[T]]:
        """The Selected Rows in Order; Without a Limit, Every One Is Read Into Memory, and pages() Reads Them in Parts."""
        return await _read(self.pages(page_size=limit), limit)

    async def count(self) -> int:
        return (await self._page(PageRequest(page_size=1))).count

    async def last(self) -> T:
        reply = await self._page(PageRequest(page_size=1))
        if not reply.HasField("last"):
            raise empty("evidence.records.list", "The Selected Records Are Empty")
        return (await self._decode(reply.last)).value

    async def follow(self) -> AsyncGenerator[RecordRow[T]]:
        """Yield the Captured Rows, Then Each New Row as It Is Captured, Until the Execution Closes."""
        execution = self._live
        if execution is None:
            raise ValueError("Follow Records: Select Them Through a Client Execution")
        await _prepare(execution, self._name)
        records = execution._client._transport.evidence.records
        frames = reopen(
            "evidence.records.watch",
            lambda: records.watch(self._name, [], Window(), self._selection()),
            execution._client._reconnect_timeout,
            closed=partial(_closed, execution),
        )
        after = -1
        try:
            async for frame in frames:
                for row in frame.records:
                    if row.sequence > after:
                        after = row.sequence
                        yield await self._decode(row, "evidence.records.watch")
        finally:
            await frames.aclose()


class SamplesSelection:
    """The Samples a Running Execution Has Saved of One Stream, Over the Whole Run or One Step."""

    def __init__(self, context: "Context", stream: type[Stream], step: str) -> None:
        self._context = context
        self._stream = context._resolve(stream)
        self._step = step

    async def count(self) -> int:
        return await self._context._host.evidence.samples.count(self._context.execution, self._stream, self._step)


class SamplesQuery[T]:
    __type_params__: ClassVar[tuple[TypeVar, ...]]

    def __init__(
        self,
        execution: "Execution",
        stream: type[Stream] | str,
        *,
        fields: Sequence[Expression | str] = (),
        between: tuple[datetime | None, datetime | None] | None = None,
        step: str | None = None,
        row_type: type[Stream] | None = None,
    ) -> None:
        self._execution = execution
        self._name, row = _selector(execution, stream, row_type)
        self._decoder = _Decoder(execution, self._name, row)
        self._plain = _Decoder(execution, self._name, None)
        self._fields = field_names(fields)
        self._step = step_name(execution, step)
        self._between = Window()
        for field, value in zip(("start", "end"), bounds(between), strict=True):
            if value is not None:
                getattr(self._between, field).FromNanoseconds(value)
        self._at: ReadCut | None = None

    def _scope(self) -> EvidenceScope:
        return EvidenceScope(execution_id=self._execution.identifier, step_id=self._step or None)

    async def _page(self, cursor: PageRequest, *, latest: bool = False) -> SamplesListResponse:
        reply = await call(
            "evidence.samples.list",
            self._execution._client._transport.evidence.samples.list(
                self._scope(),
                [self._name],
                [],
                self._fields,
                [],
                [],
                self._between,
                latest,
                at=self._at,
                page=cursor,
            ),
        )
        if self._at is None:
            self._at = reply.resolved_at
        elif self._at != reply.resolved_at:
            raise invalid("evidence.samples.list", "The Evidence Read Cut Changed")
        return reply

    async def _decode(self, raw: TelemetrySample, operation: str = "evidence.samples.list") -> SampleRow[T]:
        if raw.stream != self._name or raw.scope.execution_id != self._execution.identifier:
            raise invalid(operation, "The Host Returned a Sample Outside the Selected Execution or Stream")
        values = cast(dict[str, Any], await self._plain(raw.payload))
        return SampleRow(
            raw.sample_id,
            raw.sequence,
            _nanoseconds(raw.timestamp),
            _nanoseconds(raw.received_at),
            raw.stream,
            raw.schema_version,
            raw.source,
            cast(T, await self._decoder(raw.payload)),
            MappingProxyType({name: values[name] for name in selected_fields(self._name, values, self._fields)}),
        )

    async def pages(self, *, page_size: int = 0) -> AsyncIterator[list[SampleRow[T]]]:
        _page_size(page_size)
        await _prepare(self._execution, self._name)
        cursor = PageRequest(page_size=page_size)
        tokens: set[str] = set()
        while True:
            reply = await self._page(cursor)
            yield [await self._decode(sample) for sample in reply.samples]
            if not reply.next_page_token:
                return
            _advance(cursor, reply.next_page_token, tokens)

    async def last(self) -> T:
        """The Newest Selected Sample's Row at the Query's Read Cut; a New Query Reads the Newest Durable Sample."""
        await _prepare(self._execution, self._name)
        reply = await self._page(PageRequest(page_size=1), latest=True)
        if not reply.samples:
            raise empty("evidence.samples.list", "The Selected Samples Are Empty")
        return (await self._decode(reply.samples[-1])).value

    def follow(self) -> AsyncGenerator[SampleRow[T]]:
        """Yield the Captured Samples, Then Each New Sample as It Is Captured, Until the Execution Closes."""
        return self._follow(latest=False)

    async def _follow(self, *, latest: bool) -> AsyncGenerator[SampleRow[T]]:
        # With latest, Every Pass Reads Only the Newest Sample Beyond the Previous One.
        await _prepare(self._execution, self._name)
        samples = self._execution._client._transport.evidence.samples
        frames = reopen(
            "evidence.samples.watch",
            lambda: samples.watch(
                self._scope(),
                [self._name],
                [],
                self._fields,
                [],
                [],
                self._between,
                latest,
                page=PageRequest(page_size=1) if latest else None,
            ),
            self._execution._client._reconnect_timeout,
            closed=partial(_closed, self._execution),
        )
        after = -1
        try:
            async for frame in frames:
                for sample in frame.samples:
                    if sample.sequence > after:
                        after = sample.sequence
                        yield await self._decode(sample, "evidence.samples.watch")
        finally:
            await frames.aclose()

    async def read(self, *, limit: int = 0) -> list[SampleRow[T]]:
        """The Selected Samples in Order; Without a Limit, Every One Is Read Into Memory, and pages() Reads Them in Parts."""
        return await _read(self.pages(page_size=limit), limit)

    async def count(self) -> int:
        await _prepare(self._execution, self._name)
        if self._between.HasField("start") or self._between.HasField("end"):
            # The Host Counts a Whole Stream or Step; a Time Window Is Counted From Its Pages.
            return sum([len(page) async for page in self.pages()])
        samples = self._execution._client._transport.evidence.samples
        return await call("evidence.samples.count", samples.count(self._execution.identifier, self._name, self._step))

    async def to_polars(self) -> "polars.DataFrame":
        """Every Selected Sample as a Data Frame in Memory, One Column per Field."""
        import polars

        await _prepare(self._execution, self._name)
        rows = await self.read()
        frame = {
            "sequence": polars.Series("sequence", [row.sequence for row in rows], dtype=polars.UInt64),
            "timestamp": polars.Series("timestamp", [row.timestamp_ns for row in rows], dtype=polars.Int64).cast(
                polars.Datetime("ns", "UTC")
            ),
        }
        client = self._execution._client
        message = await client._schemas.message(client._transport, self._execution._detail, self._name)
        for name, kind in frame_columns(self._name, message, self._fields).items():
            frame[name] = polars.Series(name, [row.values[name] for row in rows], dtype=kind)
        return polars.DataFrame(list(frame.values()))


# === Public Functions === #


def field_names(fields: Sequence[Expression | str]) -> tuple[str, ...]:
    return tuple(item if isinstance(item, str) else reference(item).field for item in fields)


def bounds(between: tuple[datetime | None, datetime | None] | None) -> tuple[int | None, int | None]:
    """The Source Times a Window Keeps, Both Ends Included, in Unix Nanoseconds."""

    def nanoseconds(value: datetime | None) -> int | None:
        if value is None:
            return None
        if value.tzinfo is None:
            raise ValueError("Read Samples: Supply Timezone-Aware Bounds")
        timestamp = Timestamp()
        timestamp.FromDatetime(value)
        return timestamp.ToNanoseconds()

    start, end = between or (None, None)
    return nanoseconds(start), nanoseconds(end)


def step_name(execution: "Execution", step: str | None) -> str:
    """The Frozen Step a Client Names; Empty Selects the Whole Run."""
    detail = execution._detail
    return "" if step is None else frozen_step(detail.origin.plugin_run.test_case, detail.admitted_template.identifier, step)


# === Private Functions === #


def _selector[R: Record | Stream](
    execution: "Execution", declaration: type[R] | str, row_type: type[R] | None
) -> tuple[str, type[R] | None]:
    if isinstance(declaration, str):
        if not declaration:
            raise ValueError("Read Evidence: Supply a Nonempty Selector")
        return declaration, row_type
    if row_type is not None:
        raise TypeError("Read Evidence: Pass row_type Only With an Identifier; a Class Already Names Its Rows")
    if "." in declaration.identifier:
        return declaration.identifier, declaration
    template = execution._client.plugins._templates.get(execution.case.template)
    if template is None:
        # Another Client Ran It, So Its Saved Names Decide.
        kind, names = ("Record", execution.record_types) if issubclass(declaration, Record) else ("Stream", execution.streams)
        return saved_name(kind, names, declaration.identifier), declaration
    return template.resolve(declaration), declaration


async def _closed(execution: "Execution") -> bool:
    # Every Pass Replays Its Selection; a Clean End Is Final Only for a Pass Opened After the Execution Closed.
    await execution.refresh()
    return execution._detail.summary.state != EXECUTION_STATE_OPEN


async def _prepare(execution: "Execution", name: str) -> None:
    if not execution._detail.HasField("schemas"):
        await execution.refresh()
    await execution._client._schemas.get(execution._client._transport, execution._detail)
    if name not in {*execution.record_types, *execution.streams}:
        raise invalid("evidence.decode", "The Selector Has No Frozen Message Binding")


async def _read[R](pages: AsyncIterator[list[R]], limit: int) -> list[R]:
    rows: list[R] = []
    async for page in pages:
        rows.extend(page[: limit - len(rows)] if limit else page)
        if limit and len(rows) == limit:
            break
    return rows


def _nanoseconds(timestamp: Timestamp) -> int:
    return timestamp.seconds * 1_000_000_000 + timestamp.nanos


def _page_size(value: int) -> None:
    if value < 0:
        raise ValueError("Read Evidence: Supply a Nonnegative Page Size or Limit")


def _advance(cursor: PageRequest, token: str, tokens: set[str]) -> None:
    if token in tokens:
        raise invalid("evidence.list", "The Host Repeated a Page Token")
    tokens.add(token)
    cursor.page_token = token


# === Entry Point === #
