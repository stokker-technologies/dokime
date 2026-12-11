# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Saved Evidence Archives Verified Against Their Manifests and Read Offline."""

# === Imports === #

# Standard Library Imports
import json
import re
from collections.abc import Callable, Sequence
from hashlib import sha256
from importlib.util import find_spec
from io import BytesIO
from pathlib import Path, PurePosixPath
from shutil import rmtree
from tempfile import mkdtemp
from types import MappingProxyType
from typing import IO, TYPE_CHECKING, Any, ClassVar, TypeVar, cast, overload
from zipfile import BadZipFile, ZipFile

# Third Party Imports
# Local Imports
from ._payloads import Model, Payload
from ._transport import invalid
from ._values import RecordRow, SampleRow

# Type Checking Imports
if TYPE_CHECKING:
    import polars

# === Public Exports === #

# === Constants === #

# A Cycle Archive Holds One Folder per Execution; an Execution Archive Holds Its One Execution at the Root.
_EXECUTION = re.compile(r"(?:executions/[^/]+/)?data/execution\.json")

# Members Hash in Chunks, So Verifying a Multi-Gigabyte Stream Never Loads It Whole.
_CHUNK_BYTES = 1 << 20

# === Types === #

# === Classes === #


class Evidence:
    """A Saved Cycle or Execution Archive, or the Folder It Was Extracted To, Verified Against Every Manifest When Opened."""

    def __init__(self, executions: tuple["OfflineExecution", ...]) -> None:
        self.executions = executions

    @classmethod
    def open(cls, path: str | Path) -> "Evidence":
        root = Path(path).absolute()
        try:
            members = _Members(root)
        except BadZipFile as error:
            raise ValueError("Open Evidence: Select a Saved evidence.zip or the Folder It Was Extracted To") from error
        try:
            names = members.names()
            _verify(names, members.open)
            prefixes = sorted(name.removesuffix("data/execution.json") for name in names if _EXECUTION.fullmatch(name))
            executions = tuple(OfflineExecution(root, prefix, members.load(f"{prefix}data/execution.json")[0]) for prefix in prefixes)
        except ValueError as error:
            raise ValueError(f"Open Evidence: {error}") from error
        except (KeyError, TypeError) as error:
            raise ValueError(f"Open Evidence: Select an Archive a Current Host Sealed; It Lacks {error}") from error
        finally:
            members.close()
        return cls(executions)


class OfflineExecution:
    """One Saved Execution; Its Record Types and Streams Are the Schemas It Froze."""

    def __init__(self, root: Path, prefix: str, execution: dict[str, Any]) -> None:
        self._root = root
        self._prefix = prefix
        self.identifier: str = execution["identifier"]
        # Rows Belong to the Plugin That Ran the Execution, or to an Import, as the Host Serves Them.
        run = (execution["origin"] or {}).get("plugin_run")
        self._source: str = run["plugin"] if run is not None else "import"
        schemas = execution["schemas"]
        self._records: dict[str, int] = {row["record_type"]: row["schema_version"] for row in schemas["records"]}
        self._streams: dict[str, int] = {row["stream"]: row["schema_version"] for row in schemas["streams"]}
        self.record_types = tuple(self._records)
        self.streams = tuple(self._streams)

    @overload
    def records(self, name: str, *, row_type: None = None) -> "OfflineRecords[Any]": ...

    @overload
    def records[M: Model](self, name: str, *, row_type: type[M]) -> "OfflineRecords[M]": ...

    def records(self, name: str, *, row_type: type[Model] | None = None) -> "OfflineRecords[Any]":
        if name not in self._records:
            raise ValueError(f"Read Records: Select a Record Type This Execution Froze: {', '.join(self.record_types)}")
        if row_type is not None and not (isinstance(row_type, type) and issubclass(row_type, Model)):
            raise TypeError("Read Records: Supply a dokime_sdk Model Subclass as row_type")
        return OfflineRecords(self, name, row_type)

    def samples(self, stream: str, *, fields: Sequence[str] = ()) -> "OfflineSamples":
        if stream not in self._streams:
            raise ValueError(f"Read Samples: Select a Stream This Execution Froze: {', '.join(self.streams)}")
        if find_spec("polars") is None:
            raise ModuleNotFoundError("Read Samples: Install dokime-sdk[polars]", name="polars")
        return OfflineSamples(self, stream, fields)

    def _load(self, name: str) -> list[dict[str, Any]]:
        members = _Members(self._root)
        try:
            # An Archive Writes No File for a Kind the Execution Never Recorded.
            if self._prefix + name not in members.names():
                return []
            return members.load(self._prefix + name)
        finally:
            members.close()


class OfflineRecords[T: Payload]:
    __type_params__: ClassVar[tuple[TypeVar, ...]]

    def __init__(self, execution: OfflineExecution, name: str, row_type: type[Model] | None) -> None:
        self._execution = execution
        self._name = name
        self._row_type = row_type

    def read(self, *, limit: int = 0) -> list[RecordRow[T]]:
        if limit < 0:
            raise ValueError("Read Records: Supply a Nonnegative Limit")
        rows = self._rows()
        return rows[:limit] if limit else rows

    def count(self) -> int:
        return len(self._rows())

    def last(self) -> T:
        rows = self._rows()
        if not rows:
            raise ValueError("Read Records: Select a Record Type This Execution Captured")
        return rows[-1].value

    def _rows(self) -> list[RecordRow[T]]:
        execution = self._execution
        rows: list[RecordRow[T]] = []
        for entry in execution._load("data/records.json"):
            if entry["kind"] != f"record:{self._name}":
                continue
            payload = entry["payload"]
            # A Record Carries Its Source Time, or the Host Times It at Admission.
            at = payload.get("source_at")
            timestamp_ns = entry["source_ns"] if at is None else at["seconds"] * 1_000_000_000 + at["nanos"]
            value = payload["payload"]
            if self._row_type is not None:
                try:
                    value = self._row_type.model_validate(value)
                except ValueError as error:
                    raise ValueError(f"Read Records: Supply a row_type Matching the Frozen {self._name} Fields; {error}") from error
            rows.append(
                RecordRow(
                    f"{execution.identifier}:{entry['position']}",
                    entry["position"],
                    timestamp_ns,
                    entry["receipt_ns"],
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
        """Run One Query Over the Stream's Arrow File; a Zipped File Is Copied to a Temporary Folder First."""
        import polars

        execution = self._execution
        member = f"{execution._prefix}telemetry/{self._stream.replace('.', '-')}.arrow"
        members = _Members(execution._root)
        directory = mkdtemp(prefix="dokime-evidence-")
        try:
            path = members.path(member, directory)
            # A Declared Stream the Execution Never Sampled Has No File.
            return None if path is None else query(polars.scan_ipc(path)).collect()
        finally:
            members.close()
            rmtree(directory)


class _Members:
    """The Members of a Saved Archive: a Zip File or the Folder It Was Extracted To; close() Releases a Zip."""

    def __init__(self, root: Path) -> None:
        self._root = root
        self._archive = None if root.is_dir() else ZipFile(root)

    def names(self) -> list[str]:
        if self._archive is not None:
            return self._archive.namelist()
        return sorted(path.relative_to(self._root).as_posix() for path in self._root.rglob("*") if path.is_file())

    def open(self, name: str) -> IO[bytes]:
        if self._archive is not None:
            return self._archive.open(name)
        return (self._root / name).open("rb")

    def load(self, name: str) -> list[dict[str, Any]]:
        return json.loads(_read(self.open(name)))

    def path(self, name: str, directory: str) -> Path | None:
        if self._archive is not None:
            return Path(self._archive.extract(name, directory)) if name in self._archive.namelist() else None
        path = self._root / name
        return path if path.is_file() else None

    def close(self) -> None:
        if self._archive is not None:
            self._archive.close()


# === Public Functions === #


def verify_archive(data: bytes) -> bytes:
    """Verify a Downloaded Archive's Members Against Every Manifest."""
    archive = None
    try:
        archive = ZipFile(BytesIO(data))
        _verify(archive.namelist(), archive.open)
    except (BadZipFile, KeyError, TypeError, ValueError) as source:
        raise invalid("evidence.archive", f"Verify Evidence Archive: {source}") from source
    finally:
        if archive is not None:
            archive.close()
    return data


# === Private Functions === #


def _verify(names: Sequence[str], open_member: Callable[[str], IO[bytes]]) -> None:
    """Verify Each Member Against Every Manifest That Lists It, Hashing Each Member Once and in Chunks."""
    if len(names) != len(set(names)) or "manifest.json" not in names:
        raise ValueError("Restore a Unique Archive Inventory and Root Manifest")
    digests: dict[str, tuple[int, str]] = {}
    for manifest_name in names:
        if PurePosixPath(manifest_name).name != "manifest.json":
            continue
        prefix = manifest_name.removesuffix("manifest.json")
        manifest = json.loads(_read(open_member(manifest_name)))
        expected = {name for name in names if name.startswith(prefix) and name not in (prefix, manifest_name)}
        listed: set[str] = set()
        for entry in manifest["entries"]:
            name = prefix + entry["path"]
            if name not in expected or name in listed:
                raise ValueError(f"Restore the Exact Member Inventory of {manifest_name}; It Lists {name}")
            if name not in digests:
                digests[name] = _digest(open_member(name))
            if digests[name] != (entry["size"], entry["sha256"]):
                raise ValueError(f"Restore {name} Matching Its Manifest Digest")
            listed.add(name)
        unlisted = sorted(expected - listed)
        if unlisted:
            raise ValueError(f"Restore Every Member of {manifest_name}; It Omits {unlisted[0]}")


def _digest(source: IO[bytes]) -> tuple[int, str]:
    try:
        digest = sha256()
        size = 0
        while chunk := source.read(_CHUNK_BYTES):
            digest.update(chunk)
            size += len(chunk)
        return size, digest.hexdigest()
    finally:
        source.close()


def _read(source: IO[bytes]) -> bytes:
    try:
        return source.read()
    finally:
        source.close()


# === Entry Point === #
