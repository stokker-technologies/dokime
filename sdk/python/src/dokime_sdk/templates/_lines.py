# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Complete Lines Appended to Followed Files."""

# === Imports === #

# Standard Library Imports
import glob
import os
from dataclasses import dataclass
from pathlib import Path

# Third Party Imports

# Local Imports

# Type Checking Imports

# === Public Exports === #

# === Constants === #

_CHUNK = 1 << 20

# === Types === #

# === Classes === #


@dataclass(frozen=True)
class Line:
    path: Path
    text: str


class LineFollower:
    """Complete Lines Appended to Files After the Follower Was Created."""

    def __init__(self, *sources: str | Path, encoding: str = "utf-8") -> None:
        self._sources = tuple(os.fspath(item) for item in sources)
        self._encoding = encoding
        # Each File Maps Its (st_dev, st_ino) Identity to the Offset After Its Last Complete Line.
        self._offsets: dict[Path, tuple[tuple[int, int], int]] = {}
        for path in self._paths():
            try:
                status = path.stat()
            except FileNotFoundError:
                continue
            self._offsets[path] = ((status.st_dev, status.st_ino), status.st_size)

    def read(self) -> list[Line]:
        lines: list[Line] = []
        paths = self._paths()
        self._offsets = {path: value for path, value in self._offsets.items() if path in paths}
        for path in sorted(paths):
            try:
                with path.open("rb") as file:
                    status = os.fstat(file.fileno())
                    identity = (status.st_dev, status.st_ino)
                    known, offset = self._offsets.get(path, (identity, 0))
                    if known != identity or status.st_size < offset:
                        offset = 0
                    file.seek(offset)
                    chunk = file.read(min(status.st_size - offset, _CHUNK))
            except FileNotFoundError:
                self._offsets.pop(path, None)
                continue
            # A Trailing Partial Line Stays in the File; a Full Chunk Without a Newline Never Stalls.
            end = chunk.rfind(b"\n") + 1 or (_CHUNK if len(chunk) == _CHUNK else 0)
            parts = chunk[:end].removesuffix(b"\n").split(b"\n") if end else []
            lines.extend(Line(path, part.removesuffix(b"\r").decode(self._encoding, errors="replace")) for part in parts)
            self._offsets[path] = (identity, offset + end)
        return lines

    def _paths(self) -> set[Path]:
        paths: set[Path] = set()
        for source in self._sources:
            matches = glob.glob(source) if any(character in source for character in "*?[") else [source]
            paths.update(Path(item) for item in matches if os.path.isfile(item))
        return paths


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
