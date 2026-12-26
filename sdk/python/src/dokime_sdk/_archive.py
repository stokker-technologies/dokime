# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Saved Evidence Archives: One SQLite Catalog Beside Standard Arrow Files, Read Offline."""

# === Imports === #

# Standard Library Imports
import sqlite3
from collections.abc import Callable, Sequence
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from datetime import datetime
from hashlib import sha256
from importlib.util import find_spec
from io import BytesIO
from pathlib import Path, PurePosixPath
from shutil import rmtree
from tempfile import mkdtemp
from types import MappingProxyType
from typing import TYPE_CHECKING, Any, ClassVar, TypeVar, cast, overload
from weakref import finalize
from zipfile import BadZipFile, ZipFile

# Third Party Imports
from google.protobuf import message_factory
from google.protobuf.descriptor_pb2 import FileDescriptorSet
from google.protobuf.message import Message

# Local Imports
from ._evidence import bounds, field_names
from ._expressions import Expression, FieldExpression
from ._generated.proto.host.v1.evidence.notes_pb2 import OperatorNote
from ._generated.proto.host.v1.evidence.records_pb2 import RecordsAppendRequest
from ._generated.proto.host.v1.executions_pb2 import ArchivedResult
from ._generated.proto.model.v1.evidence_pb2 import ArtifactMetadata
from ._results import (
    artifact,
    criteria,
    decoder,
    frame_columns,
    match_fields,
    note,
    outcome,
    parameters,
    saved_name,
    selected_fields,
    stream_field,
)
from ._rows import Record, Stream
from ._schemas import pool
from ._values import Artifact, CriterionResult, Note, Outcome, RecordRow, SampleRow, Scalar, Statistics

# Type Checking Imports
if TYPE_CHECKING:
    import polars

# === Public Exports === #

# === Constants === #

# The Catalog at Every Archive's Root, and the Only Layout Version This Reader Opens.
_CATALOG = "evidence.sqlite3"
_FORMAT = 2

# Files Hash in Chunks, So Verifying a Multi-Gigabyte Stream Never Loads It Whole.
_CHUNK_BYTES = 1 << 20

# === Types === #

# === Classes === #


class _Extracted:
    """An Archive's Temporary Folder, Deleted Once Nothing Read From It Is Held, or When the Process Ends."""

    def __init__(self) -> None:
        self.path = Path(mkdtemp(prefix="dokime-evidence-"))
        finalize(self, rmtree, self.path, ignore_errors=True)


class Evidence:
    """A Saved Cycle or Execution Archive, or the Folder It Was Extracted To; Opening Checks Its Catalog, verify() Hashes Its Files."""

    def __init__(self, root: Path, folder: "_Extracted | None", executions: tuple["OfflineExecution", ...]) -> None:
        self._root = root
        self._folder = folder
        self.executions = executions

    @classmethod
    def open(cls, path: str | Path) -> "Evidence":
        root = Path(path).absolute()
        return cls._open(root, None) if root.is_dir() else cls._extract(root)

    @classmethod
    def _extract(cls, source: Path | BytesIO) -> "Evidence":
        # A Zip Is Extracted Once; Its Folder Lives as Long as the Evidence Read From It.
        try:
            with ZipFile(source) as archive:
                folder = _Extracted()
                archive.extractall(folder.path)
        except (BadZipFile, OSError) as error:
            raise ValueError("Open Evidence: Select a Saved evidence.zip or the Folder It Was Extracted To") from error
        # Every Execution Holds the Folder, So It Outlives Whichever of Them Is Still Read.
        return cls._open(folder.path, folder)

    @classmethod
    def _open(cls, root: Path, folder: "_Extracted | None") -> "Evidence":
        catalog = root / _CATALOG
        if not catalog.is_file():
            raise ValueError(f"Open Evidence: Select an Archive or Folder Holding {_CATALOG}")
        try:
            with _connect(catalog) as connection:
                (format,) = connection.execute("SELECT format FROM archive").fetchone()
                if format != _FORMAT:
                    raise ValueError(f"Export It Again From Its Host; This SDK Reads Catalog Format {_FORMAT}, Not {format}")
                _members(root, connection)
                rows = connection.execute("SELECT id,source,result,types FROM executions ORDER BY ordinal").fetchall()
                executions = tuple(OfflineExecution(root, folder, connection, *row) for row in rows)
        except sqlite3.Error as error:
            raise ValueError(f"Open Evidence: Restore a Valid Catalog; {error}") from error
        except ValueError as error:
            raise ValueError(f"Open Evidence: {error}") from error
        return cls(root, folder, executions)

    def verify(self) -> None:
        """Hash Every File the Catalog Lists and Raise ValueError Unless Each Matches Its Size and SHA-256."""
        try:
            with _connect(self._root / _CATALOG) as connection:
                _verify(self._root, connection)
        except ValueError as error:
            raise ValueError(f"Verify Evidence: {error}") from error


class OfflineExecution:
    """One Saved Execution, Read With the Names a Live One Has; What a Live One Awaits Is a Plain Attribute Here."""

    def __init__(
        self,
        root: Path,
        folder: "_Extracted | None",
        connection: sqlite3.Connection,
        identifier: str,
        source: str,
        result: bytes,
        types: bytes,
    ) -> None:
        self._root = root
        self._folder = folder
        self._types = types
        self.identifier = identifier
        # Rows Belong to the Plugin That Ran the Execution, or to an Import, as the Host Serves Them.
        self._source = source
        schemas = connection.execute(
            "SELECT kind,name,version,message FROM schemas WHERE execution=? ORDER BY rowid", (identifier,)
        ).fetchall()
        self._schemas: dict[str, tuple[int, str]] = {name: (version, message) for _, name, version, message in schemas}
        self.record_types = tuple(name for kind, name, *_ in schemas if kind == "record")
        self.streams = tuple(name for kind, name, *_ in schemas if kind == "stream")
        files = connection.execute(
            "SELECT path,stream,metadata FROM files WHERE execution=? AND role IN ('telemetry','artifact') ORDER BY rowid", (identifier,)
        ).fetchall()
        self._files: dict[str, str] = {stream: path for path, stream, _ in files if stream is not None}
        saved = ArchivedResult.FromString(result)
        self.outcome: Outcome = outcome(saved.outcome)
        self.parameters: dict[str, Scalar] = parameters(saved.parameters)
        self.criteria: tuple[CriterionResult, ...] = criteria(saved.criteria)
        self.artifacts: tuple[Artifact, ...] = tuple(
            artifact(ArtifactMetadata.FromString(metadata), None if path is None else root / path)
            for path, _, metadata in files
            if metadata is not None
        )
        notes = connection.execute("SELECT note FROM notes WHERE execution=? ORDER BY rowid", (identifier,)).fetchall()
        self.notes: tuple[Note, ...] = tuple(note(OperatorNote.FromString(value)) for (value,) in notes)

    @overload
    def records[T: Record](self, record: type[T], *, step: str | None = None) -> "OfflineRecords[T]": ...

    @overload
    def records[T: Record](self, record: str, *, step: str | None = None, row_type: type[T]) -> "OfflineRecords[T]": ...

    @overload
    def records(self, record: str, *, step: str | None = None, row_type: None = None) -> "OfflineRecords[Any]": ...

    def records(
        self, record: type[Record] | str, *, step: str | None = None, row_type: type[Record] | None = None
    ) -> "OfflineRecords[Any]":
        """Read a Record's Rows by Its Class, or by Its Saved Name, Which Returns Dictionaries Without row_type."""
        name, row = self._select("Record", self.record_types, record, row_type)
        return OfflineRecords(self, name, row, self._step(step))

    @overload
    def samples[T: Stream](
        self,
        stream: type[T],
        *,
        fields: Sequence[Expression] = (),
        between: tuple[datetime | None, datetime | None] | None = None,
        step: str | None = None,
    ) -> "OfflineSamples[T]": ...

    @overload
    def samples[T: Stream](
        self,
        stream: str,
        *,
        fields: Sequence[str] = (),
        between: tuple[datetime | None, datetime | None] | None = None,
        step: str | None = None,
        row_type: type[T],
    ) -> "OfflineSamples[T]": ...

    @overload
    def samples(
        self,
        stream: str,
        *,
        fields: Sequence[str] = (),
        between: tuple[datetime | None, datetime | None] | None = None,
        step: str | None = None,
        row_type: None = None,
    ) -> "OfflineSamples[Any]": ...

    def samples(
        self,
        stream: type[Stream] | str,
        *,
        fields: Sequence[Expression | str] = (),
        between: tuple[datetime | None, datetime | None] | None = None,
        step: str | None = None,
        row_type: type[Stream] | None = None,
    ) -> "OfflineSamples[Any]":
        """Read a Stream's Samples by Its Class, or by Its Saved Name, Which Returns Dictionaries Without row_type."""
        name, row = self._select("Stream", self.streams, stream, row_type)
        if row is not None:
            match_fields(name, self._message(name), row)
        return OfflineSamples(self, name, row, tuple(field_names(fields)), between, self._step(step))

    def statistics[N: (int, float)](
        self, field: FieldExpression[N] | FieldExpression[N | None], *, step: str | None = None
    ) -> Statistics[N]:
        """Summarize One Stream Field, as in `run.statistics(Rail.voltage)`; Every Figure Is Exact, Unlike an Open Run's Percentiles."""
        stream, name = stream_field(field)
        samples = OfflineSamples[Any](self, saved_name("Stream", self.streams, stream), None, (), None, self._step(step))
        return cast(Statistics[N], samples._statistics(name))

    def _select[R: Record | Stream](
        self, kind: str, names: Sequence[str], declaration: type[R] | str, row_type: type[R] | None
    ) -> tuple[str, type[R] | None]:
        if not isinstance(declaration, str):
            if row_type is not None:
                raise TypeError("Read Evidence: Pass row_type Only With a Saved Name; a Class Already Names Its Rows")
            return saved_name(kind, names, declaration.identifier), declaration
        if declaration not in names:
            raise ValueError(f"Read {kind} {declaration}: Select One This Execution Declared: {', '.join(names) or 'None'}")
        return declaration, row_type

    def _message(self, name: str) -> type[Message]:
        types = pool(FileDescriptorSet.FromString(self._types), "evidence.open")
        return message_factory.GetMessageClass(types.FindMessageTypeByName(self._schemas[name][1]))

    def _step(self, step: str | None) -> str:
        """The Started Step a Name Selects, Written as the Case Names It or in Full."""
        if step is None:
            return ""
        started = [name for (name,) in self._query("SELECT DISTINCT step FROM steps WHERE execution=?", (self.identifier,))]
        return saved_name("Step", started, step)

    def _query(self, sql: str, parameters: tuple[Any, ...]) -> list[tuple[Any, ...]]:
        with _connect(self._root / _CATALOG) as connection:
            return connection.execute(sql, parameters).fetchall()


class OfflineRecords[T]:
    __type_params__: ClassVar[tuple[TypeVar, ...]]

    def __init__(self, execution: OfflineExecution, name: str, row_type: type[Record] | None, step: str) -> None:
        self._execution = execution
        self._name = name
        self._decode = decoder(name, execution._message(name), row_type)
        self._where = "FROM records WHERE execution=? AND record_type=?" + (" AND step=?" if step else "")
        self._selected = (execution.identifier, name, step) if step else (execution.identifier, name)

    def read(self, *, limit: int = 0) -> list[RecordRow[T]]:
        """The Selected Rows in Order; Without a Limit, Every One Is Read Into Memory."""
        if limit < 0:
            raise ValueError("Read Records: Supply a Nonnegative Limit")
        return self._rows("ORDER BY position" + (f" LIMIT {int(limit)}" if limit else ""))

    def count(self) -> int:
        return int(self._execution._query(f"SELECT COUNT(*) {self._where}", self._selected)[0][0])

    def last(self) -> T:
        rows = self._rows("ORDER BY position DESC LIMIT 1")
        if not rows:
            raise ValueError("Read Records: The Selected Records Are Empty; Ask count() First")
        return rows[0].value

    def _rows(self, order: str) -> list[RecordRow[T]]:
        execution = self._execution
        rows = execution._query(f"SELECT position,source_ns,receipt_ns,payload {self._where} {order}", self._selected)
        return [
            RecordRow(
                f"{execution.identifier}:{position}",
                position,
                source_ns,
                receipt_ns,
                self._name,
                execution._schemas[self._name][0],
                execution._source,
                cast(T, self._decode(RecordsAppendRequest.FromString(payload).payload)),
            )
            for position, source_ns, receipt_ns, payload in rows
        ]


class OfflineSamples[T]:
    __type_params__: ClassVar[tuple[TypeVar, ...]]

    def __init__(
        self,
        execution: OfflineExecution,
        stream: str,
        row_type: type[Stream] | None,
        fields: Sequence[str],
        between: tuple[datetime | None, datetime | None] | None,
        step: str,
    ) -> None:
        if find_spec("polars") is None:
            raise ModuleNotFoundError("Read Samples: Install dokime-sdk[polars]", name="polars")
        self._execution = execution
        self._stream = stream
        self._row_type = row_type
        self._fields = fields
        self._start, self._end = bounds(between)
        self._after, self._through = 0, None
        if step:
            sql = (
                "SELECT MIN(CASE WHEN kind='step:start' THEN position END),MAX(CASE WHEN kind='step:end' THEN position END) "
                "FROM evidence WHERE execution=? AND step=? AND kind IN ('step:start','step:end')"
            )
            ((self._after, self._through),) = execution._query(sql, (execution.identifier, step))

    def read(self, *, limit: int = 0) -> list[SampleRow[T]]:
        """The Selected Samples in Order; Without a Limit, Every One Is Read Into Memory."""
        if limit < 0:
            raise ValueError("Read Samples: Supply a Nonnegative Limit")
        import polars

        storage = polars.col("_storage").struct
        frame = self._scan(
            lambda samples: (samples.head(limit) if limit else samples).select(
                storage.field("position"),
                storage.field("sequence"),
                # Harmos Keeps One Source Time; a Saved Sample's Receipt Is Its Source Time.
                storage.field("source_time").dt.epoch("ns").alias("source_ns"),
                "payload",
            )
        )
        if frame is None:
            return []
        execution = self._execution
        names = selected_fields(self._stream, dict(cast(polars.Struct, frame.schema["payload"])), self._fields)
        return [
            SampleRow(
                f"{execution.identifier}:{position}",
                sequence,
                source_ns,
                source_ns,
                self._stream,
                execution._schemas[self._stream][0],
                execution._source,
                self._value(value),
                MappingProxyType({name: value[name] for name in names}),
            )
            for position, sequence, source_ns, value in frame.iter_rows()
        ]

    def count(self) -> int:
        import polars

        frame = self._scan(lambda samples: samples.select(polars.len()))
        return 0 if frame is None else int(frame.item())

    def last(self) -> T:
        frame = self._scan(lambda samples: samples.select("payload").tail(1))
        if frame is None or frame.is_empty():
            raise ValueError("Read Samples: The Selected Samples Are Empty; Ask count() First")
        return self._value(frame.item(0, "payload"))

    def to_polars(self) -> "polars.DataFrame":
        """Every Selected Sample as a Data Frame in Memory, One Column per Field."""
        import polars

        timestamp = polars.Datetime("ns", "UTC")

        def columns(samples: polars.LazyFrame) -> polars.LazyFrame:
            declared = dict(cast(polars.Struct, samples.collect_schema()["payload"]))
            names = selected_fields(self._stream, declared, self._fields)
            return samples.select(
                polars.col("_storage").struct.field("sequence"),
                polars.col("_storage").struct.field("source_time").cast(timestamp).alias("timestamp"),
                *(polars.col("payload").struct.field(name) for name in names),
            )

        frame = self._scan(columns)
        if frame is None:
            schema: dict[str, polars.DataType | type[polars.DataType]] = {"sequence": polars.UInt64, "timestamp": timestamp}
            return polars.DataFrame(schema=schema | frame_columns(self._stream, self._execution._message(self._stream), self._fields))
        return frame

    def _statistics(self, field: str) -> Statistics[Any]:
        import polars

        def column(samples: polars.LazyFrame) -> polars.LazyFrame:
            value = polars.col("payload")
            for part in field.split("."):
                value = value.struct.field(part)
            return samples.select(value.alias("value"))

        frame = self._scan(column)
        values = polars.Series("value", [], dtype=polars.Float64) if frame is None else frame["value"].drop_nulls()
        if not values.dtype.is_numeric():
            raise TypeError(f"Read Statistics: {self._stream}.{field} Holds {values.dtype}, So It Has None; Pass a Numeric Field")
        # A Value That Is Not a Finite Number Is a Missing Measurement, as the Host Counts It.
        values = values.filter(values.is_finite()) if values.dtype.is_float() else values
        if values.is_empty():
            raise ValueError(f"Read Statistics: {self._stream}.{field} Has No Values")
        # A Whole Number's Total Stays Exact Past 64 Bits.
        total = values.sum() if values.dtype.is_float() else values.cast(polars.Int128).sum()

        def rank(quantile: float) -> float:
            return cast(float, values.quantile(quantile, interpolation="linear"))

        return Statistics(
            count=len(values),
            min=values.min(),
            max=values.max(),
            first=values[0],
            last=values[-1],
            sum=total,
            mean=float(total / len(values)),
            stddev=cast(float, values.std(ddof=0)),
            median=rank(0.5),
            p05=rank(0.05),
            p95=rank(0.95),
            p99=rank(0.99),
        )

    def _value(self, value: dict[str, Any]) -> T:
        if self._row_type is None:
            return cast(T, value)
        # The Message a Live Read Decodes, So Dates, Durations and Nested Rows Come Back the Same.
        return cast(T, self._row_type._decode(self._row_type._message()(**value)))

    def _scan(self, query: "Callable[[polars.LazyFrame], polars.LazyFrame]") -> "polars.DataFrame | None":
        """Run One Query Over the Selected Rows of the Stream's Arrow File, Which the Catalog Names."""
        import polars

        execution = self._execution
        # A Declared Stream the Execution Never Sampled Has No File.
        member = execution._files.get(self._stream)
        if member is None:
            return None
        samples = polars.scan_ipc(execution._root / member)
        storage = polars.col("_storage").struct
        if self._after:
            samples = samples.filter(storage.field("position") > self._after)
        if self._through is not None:
            samples = samples.filter(storage.field("position") < self._through)
        if self._start is not None:
            samples = samples.filter(storage.field("source_time").dt.epoch("ns") >= self._start)
        if self._end is not None:
            samples = samples.filter(storage.field("source_time").dt.epoch("ns") <= self._end)
        return query(samples).collect()


# === Public Functions === #

# === Private Functions === #


def _connect(path: Path) -> "closing[sqlite3.Connection]":
    """Open the Catalog Read-Only; the Connection Closes When Its Block Ends."""
    return closing(sqlite3.connect(f"{path.as_uri()}?mode=ro", uri=True))


def _members(root: Path, connection: sqlite3.Connection) -> list[tuple[str, Path, int, bytes]]:
    """Every File the Catalog Lists, Each Inside the Folder and Present, With Its Recorded Size and SHA-256."""
    members = []
    for member, size, expected in connection.execute("SELECT path,size,sha256 FROM files WHERE path IS NOT NULL"):
        relative = PurePosixPath(member)
        if relative.is_absolute() or ".." in relative.parts:
            raise ValueError(f"Restore a Catalog Naming Only Files Inside the Archive; It Lists {member}")
        path = root.joinpath(*relative.parts)
        if not path.is_file():
            raise ValueError(f"Restore {member}, Which the Catalog Lists")
        members.append((member, path, size, expected))
    return members


def _verify(root: Path, connection: sqlite3.Connection) -> None:
    """Hash Every Listed File on Every Core, in Chunks, Against Its Recorded Size and SHA-256."""

    def matches(path: Path, size: int, expected: bytes) -> bool:
        digest = sha256()
        length = 0
        with path.open("rb") as source:
            while chunk := source.read(_CHUNK_BYTES):
                digest.update(chunk)
                length += len(chunk)
        return (length, digest.digest()) == (size, expected)

    members = _members(root, connection)
    with ThreadPoolExecutor() as pool:
        results = pool.map(lambda entry: matches(*entry[1:]), members)
        for (member, *_), matched in zip(members, results, strict=True):
            if not matched:
                raise ValueError(f"Restore {member} Matching Its Catalog Digest")


# === Entry Point === #
