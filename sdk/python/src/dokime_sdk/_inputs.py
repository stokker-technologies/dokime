# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""File Parameter Assets and Verified Execution Copies."""

# === Imports === #

# Standard Library Imports
import asyncio
import hashlib
import inspect
import os
import tempfile
from collections.abc import Awaitable, Callable, Sequence
from dataclasses import replace
from pathlib import Path

# Third Party Imports
from google.protobuf.message import Message
from harmos import VISIBILITY_PROTECTED
from harmos.plugin import Context, operation

# Local Imports
from ._authoring import _Suite
from ._generated.host import HostFilesResource
from ._generated.proto.model.v1.files_pb2 import FilesContribution
from ._generated.proto.model.v1.scalar_pb2 import FileValue
from ._generated.proto.model.v1.suites_pb2 import Suites
from ._generated.proto.plugin.v1.files_pb2 import FilesReadRequest, FilesReadResponse
from ._parameters import Parameters
from ._values import File

# Type Checking Imports

# === Public Exports === #

# === Constants === #

_MEDIA_TYPES = {".xml": "application/xml", ".json": "application/json", ".txt": "text/plain", ".csv": "text/csv"}

# === Types === #

# === Classes === #

# === Public Functions === #


def register(
    identifier: str, suites: Sequence[_Suite], methods: dict[str, Callable[..., Awaitable[object]]], contributions: list[Message]
) -> None:
    catalog = next(item for item in contributions if isinstance(item, Suites))
    assets: dict[bytes, Path] = {}
    for suite, definition in zip(suites, catalog.suites, strict=True):
        for template, declared in zip(suite.templates, definition.templates, strict=True):
            owner = template.parameters or Parameters
            for field in declared.parameters:
                name = field.metadata.identifier
                stated = owner._parameters[name].default
                if not isinstance(stated, File):
                    continue
                default = stated._asset
                try:
                    path = _asset(owner, default)
                    digest = _digest(path)
                    field.expression.literal.file.CopyFrom(
                        FileValue(
                            name=path.name,
                            sha256=digest,
                            size_bytes=path.stat().st_size,
                            media_type=_MEDIA_TYPES.get(path.suffix.lower(), "application/octet-stream"),
                        )
                    )
                except (ValueError, OSError) as error:
                    raise ValueError(f"Declare File Parameter {name}: Supply an Existing File Under assets/ at {default}") from error
                assets[digest] = path
    if not assets:
        return

    async def read(adapter: object, transport: Context, request: FilesReadRequest) -> Message:
        path = assets.get(request.sha256)
        if path is None:
            raise ValueError("Read Default: Select a Declared Asset Digest")

        asset = path

        def chunk() -> bytes:
            with asset.open("rb") as stream:
                stream.seek(request.offset)
                return stream.read(min(request.max_bytes, 1024 * 1024))

        return FilesReadResponse(data=await asyncio.to_thread(chunk))

    action = f"{identifier}.inputs.read"
    methods["read_default"] = operation(action, request=FilesReadRequest, response=FilesReadResponse, visibility=VISIBILITY_PROTECTED)(read)
    contributions.append(FilesContribution(read=action))


async def download(files: HostFilesResource, item: File) -> File:
    value = FileValue.FromString(item._wire)
    if (
        len(value.sha256) != 32
        or item.digest != value.sha256.hex()
        or item.name != value.name
        or not value.HasField("file")
        or value.file.sha256 != value.sha256
        or value.file.length != value.size_bytes
        or item.name in ("", ".", "..")
        or any(c in item.name for c in "/\\:\0")
    ):
        raise ValueError("Read Input: Supply a Published File With a Safe Name and Verified Digest")
    cache = os.getenv("LOCALAPPDATA") if os.name == "nt" else os.getenv("XDG_CACHE_HOME")
    path = (Path(cache) if cache else Path.home() / ".cache") / "dokime" / "inputs" / item.digest / item.name
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.is_file() and await asyncio.to_thread(_digest, path) == value.sha256:
        path.chmod(0o444)
        return replace(item, _path=path)
    digest = hashlib.sha256()
    offset = 0
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as output:
        temporary = Path(output.name)
    try:
        with temporary.open("wb") as stream:
            while offset < value.size_bytes:
                page = await files.read(value.file, offset, 0)
                if not page.data or offset + len(page.data) > value.size_bytes:
                    raise ValueError(f"Read Input: Restore the Complete Bytes of {item.name}")
                digest.update(page.data)
                stream.write(page.data)
                offset += len(page.data)
        if digest.digest() != value.sha256:
            raise ValueError(f"Read Input: Restore the SHA-256 Digest of {item.name}")
        temporary.chmod(0o444)
        try:
            temporary.replace(path)
        except PermissionError:
            # Windows Protects a Read-Only Winner From Concurrent Replacement.
            if not path.is_file():
                raise
            if await asyncio.to_thread(_digest, path) != value.sha256:
                path.chmod(0o600)
                temporary.replace(path)
    finally:
        if temporary.exists():
            temporary.chmod(0o600)
            temporary.unlink()
    return replace(item, _path=path)


# === Private Functions === #


def _asset(owner: type[Parameters], default: str) -> Path:
    if not default.startswith("assets/") or "\\" in default or ":" in default or ".." in default.split("/"):
        raise ValueError(default)
    configured = os.getenv("DOKIME_PLUGIN_ROOT")
    root = (
        Path(configured)
        if configured
        else next(
            (
                folder
                for folder in Path(inspect.getfile(owner)).resolve().parents
                if (folder / "dokime.toml").is_file() or (folder / "dokime.json").is_file()
            ),
            None,
        )
    )
    if root is None:
        raise ValueError(default)
    root = root.resolve(strict=True)
    assets = (root / "assets").resolve(strict=True)
    path = (root / default).resolve(strict=True)
    if root not in assets.parents or not path.is_relative_to(assets) or not path.is_file():
        raise ValueError(default)
    return path


def _digest(path: Path) -> bytes:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").digest()


# === Entry Point === #
