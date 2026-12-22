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
import json
import sqlite3
from collections.abc import Callable, Sequence
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from hashlib import sha256
from importlib.util import find_spec
from pathlib import Path, PurePosixPath
from tempfile import TemporaryDirectory
from types import MappingProxyType
from typing import TYPE_CHECKING, Any, ClassVar, TypeVar, cast, overload
from zipfile import BadZipFile, ZipFile

# Third Party Imports
# Local Imports
from ._rows import Record
from ._values import RecordRow, SampleRow

# Type Checking Imports
if TYPE_CHECKING:
    import polars

# === Public Exports === #

# === Constants === #

# The Catalog at Every Archive's Root, and the Only Layout Version This Reader Opens.
_CATALOG = "evidence.sqlite3"
_FORMAT = 1

# Files Hash in Chunks, So Verifying a Multi-Gigabyte Stream Never Loads It Whole.
_CHUNK_BYTES = 1 << 20

# === Types === #

# === Classes === #


class Evidence:
    """A Saved Cycle or Execution Archive, or the Folder It Was Extracted To; Opening Checks Its Catalog, verify() Hashes Its Files."""

    def __init__(self, root: Path, folder: TemporaryDirectory[str] | None, executions: tuple["OfflineExecution", ...]) -> None:
        self._root = root
        self._folder = folder
        self.executions = executions

    @classmethod
    def open(cls, path: str | Path) -> "Evidence":
        root = Path(path).absolute()
        if not root.is_dir():
            # A Zip Is Extracted Once; Its Folder Lives as Long as the Evidence Read From It.
            try:
                with ZipFile(root) as archive:
                    folder = TemporaryDirectory(prefix="dokime-evidence-", ignore_cleanup_errors=True)
                    archive.extractall(folder.name)
            except (BadZipFile, OSError) as error:
                raise ValueError("Open Evidence: Select a Saved evidence.zip or the Folder It Was Extracted To") from error
            # Every Execution Holds the Folder, So It Outlives Whichever of Them Is Still Read.
            return cls._open(Path(folder.name), folder)
        return cls._open(root, None)

    @classmethod
    def _open(cls, root: Path, folder: TemporaryDirectory[str] | None) -> "Evidence":
        catalog = root / _CATALOG
        if not catalog.is_file():
            raise ValueError(f"Open Evidence: Select an Archive or Folder Holding {_CATALOG}")
        try:
            with _connect(catalog) as connection:
                (format,) = connection.execute("SELECT format FROM archive").fetchone()
                if format != _FORMAT:
                    raise ValueError(f"Select an Archive in Catalog Format {_FORMAT}, Not {format}")
                _members(root, connection)
                rows = connection.execute("SELECT id,source FROM executions ORDER BY ordinal").fetchall()
                executions = tuple(OfflineExecution(root, folder, identifier, source, connection) for identifier, source in rows)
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
    """One Saved Execution; Its Record Types and Streams Are the Schemas It Froze."""

    def __init__(
        self, root: Path, folder: TemporaryDirectory[str] | None, identifier: str, source: str, connection: sqlite3.Connection
    ) -> None:
        self._root = root
        self._folder = folder
        self.identifier = identifier
        # Rows Belong to the Plugin That Ran the Execution, or to an Import, as the Host Serves Them.
        self._source = source
        schemas = connection.execute("SELECT kind,name,version FROM schemas WHERE execution=? ORDER BY rowid", (identifier,)).fetchall()
        self._records: dict[str, int] = {name: version for kind, name, version in schemas if kind == "record"}
        self._streams: dict[str, int] = {name: version for kind, name, version in schemas if kind == "stream"}
        files = connection.execute("SELECT stream,path FROM files WHERE execution=? AND role='telemetry'", (identifier,)).fetchall()
        self._files: dict[str, str] = dict(files)
        self.record_types = tuple(self._records)
        self.streams = tuple(self._streams)

    @overload
    def records(self, name: str, *, row_type: None = None) -> "OfflineRecords[Any]": ...

    @overload
    def records[R: Record](self, name: str, *, row_type: type[R]) -> "OfflineRecords[R]": ...

    def records(self, name: str, *, row_type: type[Record] | None = None) -> "OfflineRecords[Any]":
        if name not in self._records:
            raise ValueError(f"Read Records: Select a Record Type This Execution Froze: {', '.join(self.record_types)}")
        if row_type is not None and not (isinstance(row_type, type) and issubclass(row_type, Record)):
            raise TypeError("Read Records: Supply a Record Class as row_type")
        return OfflineRecords(self, name, row_type)

    def samples(self, stream: str, *, fields: Sequence[str] = ()) -> "OfflineSamples":
        if stream not in self._streams:
            raise ValueError(f"Read Samples: Select a Stream This Execution Froze: {', '.join(self.streams)}")
        if find_spec("polars") is None:
            raise ModuleNotFoundError("Read Samples: Install dokime-sdk[polars]", name="polars")
        return OfflineSamples(self, stream, fields)

    def _query(self, sql: str, parameters: tuple[Any, ...]) -> list[tuple[Any, ...]]:
        with _connect(self._root / _CATALOG) as connection:
            return connection.execute(sql, parameters).fetchall()


class OfflineRecords[T]:
    __type_params__: ClassVar[tuple[TypeVar, ...]]

    def __init__(self, execution: OfflineExecution, name: str, row_type: type[Record] | None) -> None:
        self._execution = execution
        self._name = name
        self._row_type = row_type

    def read(self, *, limit: int = 0) -> list[RecordRow[T]]:
        if limit < 0:
            raise ValueError("Read Records: Supply a Nonnegative Limit")
        return self._rows("ORDER BY position" + (f" LIMIT {int(limit)}" if limit else ""))

    def count(self) -> int:
        execution = self._execution
        sql = "SELECT COUNT(*) FROM records WHERE execution=? AND record_type=?"
        return int(execution._query(sql, (execution.identifier, self._name))[0][0])

    def last(self) -> T:
        rows = self._rows("ORDER BY position DESC LIMIT 1")
        if not rows:
            raise ValueError("Read Records: Select a Record Type This Execution Captured")
        return rows[0].value

    def _rows(self, order: str) -> list[RecordRow[T]]:
        execution = self._execution
        sql = f"SELECT position,source_ns,receipt_ns,value FROM records WHERE execution=? AND record_type=? {order}"
        rows: list[RecordRow[T]] = []
        for position, source_ns, receipt_ns, text in execution._query(sql, (execution.identifier, self._name)):
            value = json.loads(text)
            if self._row_type is not None:
                try:
                    value = self._row_type._holding(self._row_type._model.model_validate(value))
                except ValueError as error:
                    raise ValueError(f"Read Records: Supply a row_type Matching the Frozen {self._name} Fields; {error}") from error
            rows.append(
                RecordRow(
                    f"{execution.identifier}:{position}",
                    position,
                    source_ns,
                    receipt_ns,
                    self._name,
                    execution._records[self._name],
                    execution._source,
                    cast(T, value),
                )
            )
        return rows


class OfflineSamples:
    def __init__(self, execution: OfflineExecution, stream: str, fields: Sequence[str]) -> None:
        self._execution = execution
        self._stream = stream
        # A Dotted Field Selects Its Top-Level Row Field, as the Host Selects It.
        self._fields = {field.split(".")[0] for field in fields}

    def read(self, *, limit: int = 0) -> list[SampleRow[Any]]:
        if limit < 0:
            raise ValueError("Read Samples: Supply a Nonnegative Limit")
        import polars

        storage = polars.col("_storage").struct

        def columns(samples: polars.LazyFrame) -> polars.LazyFrame:
            return (samples.head(limit) if limit else samples).select(
                storage.field("position"),
                storage.field("sequence"),
                # Harmos Keeps One Source Time; a Saved Sample's Receipt Is Its Source Time.
                storage.field("source_time").dt.epoch("ns").alias("source_ns"),
                "payload",
            )

        frame = self._scan(columns)
        if frame is None:
            return []
        execution = self._execution
        names = self._names(frame.schema["payload"])
        rows: list[SampleRow[Any]] = []
        for row in frame.iter_rows(named=True):
            value = row["payload"]
            rows.append(
                SampleRow(
                    f"{execution.identifier}:{row['position']}",
                    row["sequence"],
                    row["source_ns"],
                    row["source_ns"],
                    self._stream,
                    execution._streams[self._stream],
                    execution._source,
                    value,
                    MappingProxyType({name: value[name] for name in names}),
                )
            )
        return rows

    def count(self) -> int:
        import polars

        frame = self._scan(lambda samples: samples.select(polars.len()))
        return 0 if frame is None else frame.item()

    def last(self) -> dict[str, Any]:
        frame = self._scan(lambda samples: samples.select("payload").tail(1))
        if frame is None or frame.is_empty():
            raise ValueError("Read Samples: Select a Stream This Execution Sampled")
        return frame.item(0, "payload")

    def to_polars(self) -> "polars.DataFrame":
        import polars

        timestamp = polars.Datetime("ns", "UTC")

        def columns(samples: polars.LazyFrame) -> polars.LazyFrame:
            names = self._names(samples.collect_schema()["payload"])
            return samples.select(
                polars.col("_storage").struct.field("sequence"),
                polars.col("_storage").struct.field("source_time").cast(timestamp).alias("timestamp"),
                *(polars.col("payload").struct.field(name) for name in names),
            )

        frame = self._scan(columns)
        if frame is None:
            return polars.DataFrame([polars.Series("sequence", [], dtype=polars.UInt64), polars.Series("timestamp", [], dtype=timestamp)])
        return frame

    def _names(self, values: "polars.DataType") -> list[str]:
        """The Selected Row Fields in Name Order, Like the Live Columns."""
        declared = [field.name for field in cast("polars.Struct", values).fields]
        unknown = sorted(self._fields.difference(declared))
        if unknown:
            raise ValueError(f"Read Samples: Select Fields {self._stream} Declares; It Has No {', '.join(unknown)}")
        return sorted(name for name in declared if not self._fields or name in self._fields)

    def _scan(self, query: "Callable[[polars.LazyFrame], polars.LazyFrame]") -> "polars.DataFrame | None":
        """Run One Query Over the Stream's Arrow File, Which the Catalog Names."""
        import polars

        execution = self._execution
        # A Declared Stream the Execution Never Sampled Has No File.
        member = execution._files.get(self._stream)
        return None if member is None else query(polars.scan_ipc(execution._root / member)).collect()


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
