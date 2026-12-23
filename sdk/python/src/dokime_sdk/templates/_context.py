# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Typed Host Resources Scoped to One Library Invocation."""

# === Imports === #

# Standard Library Imports
from collections import ChainMap
from collections.abc import Callable, Mapping, Sequence
from datetime import datetime, timedelta
from fractions import Fraction
from os import PathLike
from typing import TYPE_CHECKING, Any, cast, overload

# Third Party Imports
from google.protobuf.timestamp_pb2 import Timestamp
from harmos import plugin

# Local Imports
from .. import _inputs, _prompts, operations
from .._authoring import TraceabilityEntry, _Template, frozen_step
from .._client import create_note
from .._evidence import RecordsQuery, SamplesSelection
from .._expressions import Expression, FieldExpression, reference
from .._generated.proto.host.v1.documents_pb2 import DocumentsAppendPartsRequest
from .._generated.proto.model.v1.evidence_pb2 import ArtifactScope, Window
from .._generated.proto.model.v1.execution_pb2 import ExecutionProgressValue, TestCase
from .._generated.proto.model.v1.scalar_pb2 import Value
from .._names import build_identifier
from .._prompts import Prompt
from .._rows import Record, Stream
from .._transfers import publish_artifact
from .._transport import empty
from .._values import Artifact, File, Note, Scalar, Statistics, Termination, decode, seconds
from ._captures import Capture, CaptureResult, Environment, Source
from ._documents import Section, SectionCard
from ._parts import _Card

# Type Checking Imports
if TYPE_CHECKING:
    from .._plugin import Plugin

# === Public Exports === #


# === Constants === #

_PART_BYTES = 1024 * 1024

# === Types === #

# === Classes === #


class Context(operations.Context):
    def __init__(
        self,
        transport: plugin.Context,
        owner: "Plugin",
        template: _Template,
        case: TestCase,
        *,
        termination: int | None = None,
    ) -> None:
        super().__init__(transport, owner)
        self._execution = transport.scope()
        self.termination = Termination(termination) if termination is not None else None
        self._template = template
        self._case = case
        self._stream_identities = ChainMap(template._streams, owner._streams)

    async def _download(self, values: dict[str, Scalar]) -> dict[str, Scalar]:
        """The Parameters With Every File Available Locally."""
        return {name: await _inputs.download(self._host.files, item) if isinstance(item, File) else item for name, item in values.items()}

    @property
    def execution(self) -> str:
        return self._execution

    @overload
    async def prompt[P: Prompt](self, question: P, *, description: str | None = None) -> P: ...

    @overload
    async def prompt(self, question: str, *, choices: Sequence[str] = ()) -> str: ...

    async def prompt(self, question: Prompt | str, *, description: str | None = None, choices: Sequence[str] = ()) -> Prompt | str:
        """Open a Form and Return It as Submitted, or Ask a Question and Return the Choice, Empty Without Choices.

        `description` replaces the one the form declares. When the operator cancels, `PromptCancelled` is raised.
        """
        if isinstance(question, Prompt):
            if choices:
                raise ValueError(f"Ask {question.label}: Declare Its Choices on a Field")
            definition = question._definition(self._member(question.identifier), description)
        elif description is not None:
            raise ValueError(f"Ask {question}: Write a Prompt Class to Add a Description")
        else:
            definition = _prompts.question(self._member("question"), question, choices)
        response = await self._host.prompts.create(definition.metadata.identifier, definition)
        answer = _prompts.answered(definition, response)
        if isinstance(question, Prompt):
            return question._holding({name: decode(value) for name, value in answer.values.items()})
        return answer.choice

    def _member(self, identifier: str) -> str:
        return build_identifier(identifier, prefix=self._template.identifier)

    async def record(self, row: Record) -> int:
        """Write One Record Now; Its Class Says Which."""
        kind = self._resolve(type(row))
        response = await self._host.evidence.records.append(
            self.execution, kind, row._encode().SerializeToString(), _timestamp(await self.now())
        )
        return response.ordinal

    async def sample[T: Stream](
        self,
        stream: type[T],
        rows: Sequence[T] | Mapping[str, Sequence[Any]],
        *,
        interval: float | timedelta | None = None,
        start: datetime | None = None,
    ) -> None:
        """Write Rows This Step Measured, `interval` Apart, to a Stream Its Template Lists Without an Observer.

        Pass rows, or a dictionary with one array per field. Without `start`, the last row lands now.
        """
        identity, count = self._resolve(stream), stream._count(rows)
        interval_ns = 0 if interval is None else round(seconds(interval) * 1_000_000_000)
        if interval_ns <= 0 and (interval is not None or count > 1):
            raise ValueError(f"Sample {stream.__name__}: Give a Positive interval Between Rows, in Seconds or a timedelta")
        at, first, size = None if start is None else _timestamp(start), 0, _PART_BYTES
        while first < count:
            # A Part Stays Well Within the Host's Message Limit; Rows Above One Byte Halve It Until It Fits.
            size = min(size, count - first)
            columns = stream._columns(identity, stream._slice(rows, first, size)).SerializeToString()
            if len(columns) > _PART_BYTES and size > 1:
                size //= 2
                continue
            part = await self._host.evidence.samples.append(
                self.execution, identity, interval_ns, size, count - first, columns, start_at=at
            )
            first += size
            at = Timestamp()
            at.FromNanoseconds(part.ToNanoseconds() + size * interval_ns)

    def records[T: Record](self, record: type[T], *, step: Callable[..., object] | str | None = None) -> "RecordsQuery[T]":
        """Read a Record's Rows; a Text Observer's Are Its `matches`."""
        return RecordsQuery._for_context(self, record, step=self._step(step))

    def samples(self, stream: type[Stream], *, step: Callable[..., object] | str | None = None) -> SamplesSelection:
        """The Samples Saved So Far, as in `await ctx.samples(Rail).count()`."""
        return SamplesSelection(self, stream, self._step(step))

    async def statistics[N: (int, float)](
        self,
        field: FieldExpression[N] | FieldExpression[N | None],
        *,
        step: Callable[..., object] | str | None = None,
    ) -> Statistics[N]:
        """Summarize One Stream Field, as in `ctx.statistics(Rail.voltage, step=self.hold)`; Refused While It Has No Values."""
        if not isinstance(field, Expression) or field.message.WhichOneof("kind") != "stream":
            raise TypeError("Read Statistics: Pass One Stream Field, Such as Rail.voltage; a Calculated Value Has None")
        selected = reference(field)
        identities = {stream.identifier: identity for stream, identity in self._template._streams.items()}
        response = await self._host.evidence.statistics(
            identities.get(selected.identifier, selected.identifier), [], Window(), [], selected.field, self._step(step)
        )
        value = response.statistics
        if value.count == 0:
            within = "" if step is None else f" in Step {step if isinstance(step, str) else getattr(step, '__name__', step)}"
            raise empty("evidence.statistics", f"{selected.identifier}.{selected.field} Has No Values{within}")

        def own(item: Value) -> N:
            number = decode(item)
            # A Total Past 64 Bits Travels as an Exact Fraction Over One.
            return cast(N, int(number) if isinstance(number, Fraction) else number)

        def real(item: Value) -> float:
            return float(cast(Fraction | float, decode(item)))

        return Statistics(
            count=value.count,
            min=own(value.min),
            max=own(value.max),
            first=own(value.first),
            last=own(value.last),
            sum=own(value.sum),
            mean=real(value.mean),
            stddev=value.stddev,
            median=real(value.median),
            p05=real(value.p05),
            p95=real(value.p95),
            p99=real(value.p99),
        )

    def _step(self, step: Callable[..., object] | str | None) -> str:
        """The Frozen Step to Read: a Handler Only One Step Runs, or a Step's Identifier Within the Case."""
        if step is None:
            return ""
        template = self._template.identifier or ""
        if isinstance(step, str):
            return frozen_step(self._case, template, step)
        return frozen_step(self._case, template, getattr(step, "__name__", ""), operation=self._resolve(step))

    def _resolve(self, declaration: object) -> str:
        return self._template.resolve(declaration)

    async def progress(self, completed: int, total: int, *, label: str = "") -> None:
        current = await self._host.executions.progress.get()
        await self._host.executions.progress.set(ExecutionProgressValue(completed=completed, total=total, label=label), current.revision)

    async def traceability(self, entry: TraceabilityEntry) -> None:
        """Write One Line of the Execution's Traceability, Replacing the One With Its Identifier."""
        current = await self._host.evidence.traceability.get(entry=entry.identifier)
        await self._host.evidence.traceability.set(entry._definition(), current.revision, entry.identifier)

    async def document(self, part: Section | SectionCard, *, section: str = "") -> None:
        """Add a Section, or a Card, to the Execution's Document, Inside the Section Named if One Is."""
        if not isinstance(part, (Section, _Card)):
            raise TypeError("Extend Document: Pass One Section or Card")
        extension = DocumentsAppendPartsRequest(section=section)
        if isinstance(part, Section):
            extension.subsection.CopyFrom(part.message)
        else:
            extension.card.CopyFrom(part.card)
        self._template.qualify(extension)
        await self._host.documents.append_parts(
            self.execution,
            section,
            subsection=extension.subsection if isinstance(part, Section) else None,
            card=extension.card if isinstance(part, _Card) else None,
        )

    async def note(self, text: str) -> Note:
        return await create_note(self._host, "", self.execution, text, None)

    async def artifact(self, name: str, content: bytes | PathLike[str], *, caption: str = "", mime: str = "") -> Artifact:
        """Attach bytes or a file, as in `ctx.artifact("scope/burst-01.png", Path("burst-01.png"), caption="Load step at 5 A")`.

        The folder comes from the name, and the type from its extension unless `mime` states it. The caption shows beside the
        file in the app and the report.
        """
        scope = ArtifactScope(execution_id=self.execution)
        return await publish_artifact(self._host, scope, name, content, caption=caption, mime=mime)

    async def copy(self, source: Source, output: str) -> CaptureResult:
        """Copy the Selected Files Once, as They Are Now, Into Complete Execution Artifacts."""
        return CaptureResult._from_wire(await self._host.files.captures.copy(source.message, output))

    async def stream(self, source: Source, output: str, *, interval: float | timedelta = 1.0, interval_setting: str = "") -> Capture:
        """Append Each Selected File's New Bytes to One Growing Artifact Every Interval Until the Capture Stops."""
        interval_ms = await self._interval_ms(interval, interval_setting)
        return Capture(await self._host.files.captures.stream(source.message, output, interval_ms))

    async def mirror(self, source: Source, output: str, *, interval: float | timedelta = 1.0, interval_setting: str = "") -> Capture:
        """Copy Every New or Changed File Whole Every Interval Until the Capture Stops, Keeping One Artifact per File With Its Latest Version."""
        interval_ms = await self._interval_ms(interval, interval_setting)
        return Capture(await self._host.files.captures.mirror(source.message, output, interval_ms))

    async def _interval_ms(self, interval: float | timedelta, interval_setting: str) -> int:
        if not interval_setting:
            return round(seconds(interval) * 1000)
        # The Request Names a Plugin Entry, Never a Setting: Omitted, It Selects the Calling Plugin.
        value = (await self._transport.settings()).value.values.get(interval_setting)
        if value is None or value.WhichOneof("value") != "duration":
            raise ValueError(f"Read Setting {interval_setting}: Configure a Duration in the Plugin Settings")
        return value.duration.ToMilliseconds()

    async def environment(self) -> Environment:
        value = await self._host.backend.environment()
        return Environment(value.backend_pid, value.in_step)


# === Public Functions === #

# === Private Functions === #


def _timestamp(value: datetime) -> Timestamp:
    timestamp = Timestamp()
    timestamp.FromDatetime(value)
    return timestamp


# === Entry Point === #
