# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"Build Benchmark Executables and Matching Native Hosts"

# === Imports === #

# Standard Library Imports
import argparse
import json
import os
import shutil
import subprocess
import sys
from collections.abc import Sequence
from pathlib import Path

# Third Party Imports
# Local Imports
from .. import temporary
from ..process import spawn_flags
from ..test import archive
from . import paths, report

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #

# === Public Functions === #


def build(
    directory: Path,
    extra: Sequence[str] = (),
    selection: Sequence[str] = ("--workspace", "--bins", "--benches"),
) -> Path:
    output = paths.output(directory, "build", "bench")
    messages = output / "bench/compiler.json"
    messages.parent.mkdir(parents=True, exist_ok=True)
    messages.unlink(missing_ok=True)

    command = [
        "cargo",
        "build",
        "--locked",
        *selection,
        "--profile",
        "bench",
        "--message-format=json-render-diagnostics",
        *extra,
    ]
    staging_directory = temporary.Directory()
    staging = staging_directory.path
    try:
        raw = staging / "compiler.json"
        written = raw.open("w", encoding="utf-8")
        try:
            subprocess.run(
                command,
                stdin=sys.stdin,
                stderr=sys.stderr,
                creationflags=spawn_flags(),
                cwd=directory,
                stdout=written,
                check=True,
            )
        finally:
            written.close()
        for kind in ("bin", "bench"):
            (staging / kind).mkdir()

        events = []
        files = []
        benchmarks = False
        for line in raw.read_text(encoding="utf-8").splitlines():
            event = json.loads(line)
            executable = event.get("executable")
            kinds = event.get("target", {}).get("kind", [])
            kind = (
                "bench"
                if "bench" in kinds
                else "bin"
                if kinds in (["bin"], ["example"]) and not event.get("profile", {}).get("test")
                else None
            )
            if executable and kind:
                benchmarks = benchmarks or kind == "bench"
                source = Path(executable)
                destination = output / kind / source.name
                shutil.copy2(source, staging / kind / source.name)
                event["executable"] = destination.relative_to(directory).as_posix()
                event["manifest_path"] = Path(event["manifest_path"]).relative_to(directory).as_posix()
                files.append(event["executable"])
            events.append(json.dumps(event))

        if not benchmarks:
            raise ValueError("Build Bench: no benchmark target was built")
        for kind in ("bin", "bench"):
            paths.replace(directory, staging / kind, output / kind, origin=staging)
        messages.write_text("\n".join(events) + "\n", encoding="utf-8")
        files.append(messages.relative_to(directory).as_posix())
        archive.stamp(directory, "bench", files)
    finally:
        staging_directory.close()
    return messages


def main() -> None:
    parser = argparse.ArgumentParser(description="Build Benchmarks and Matching Hosts in the Bench Profile")
    parser.add_argument("--binary", choices=("protocol", "storage", "plugins"))
    parser.add_argument("extra", nargs=argparse.REMAINDER)
    options = parser.parse_args()
    extra = options.extra[1:] if options.extra[:1] == ["--"] else options.extra
    directory = Path.cwd()
    output = paths.output(directory, "build", "bench")
    report.generate()
    if options.binary in ("protocol", "storage"):
        package = "dokime-protocol" if options.binary == "protocol" else "dokime-benches"
        print(build(directory, extra, ("--package", package, "--bench", options.binary)))
        return
    selection = (
        ("--package", "dokime-benches", "--package", "dokime", "--bench", "plugins", "--example", "thermal")
        if options.binary
        else ("--workspace", "--bins", "--benches", "--example", "thermal")
    )
    messages = build(directory, extra, selection)
    stamp = json.loads((output / "fixtures/stamp.json").read_text(encoding="utf-8"))
    archive.stamp(directory, "bench", [*stamp["files"], _thermal(directory)], stamp["metadata"])
    print(messages)


# === Private Functions === #


def _thermal(directory: Path) -> str:
    """Copy the Built Thermal Example Where the Plugins Bench Finds the Rust Reference Plugin."""
    output = paths.output(directory, "build", "bench")
    fixtures = output / "fixtures/host"
    fixtures.mkdir(parents=True, exist_ok=True)
    extension = ".exe" if os.name == "nt" else ""
    fixture = fixtures / f"dokime-rust-thermal{extension}"
    shutil.copy2(output / "bin" / f"thermal{extension}", fixture)
    return fixture.relative_to(directory).as_posix()


# === Entry Point === #

if __name__ == "__main__":
    main()
