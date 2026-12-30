# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Bundle Shipped Plugins and Sign the Windows Programs That Every Archive and Installer Takes."""

# === Imports === #

# Standard Library Imports
import argparse
import os
import subprocess
import sys
from pathlib import Path

# Third Party Imports
# Local Imports
from dokime_tools import policy
from dokime_tools.build import paths
from dokime_tools.process import spawn_flags

from .staging import stage_file

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #

# === Public Functions === #


def bundle(root: Path, output: Path, plugin: str) -> Path:
    """Bundle One Shipped Plugin With the Command-Line Tool Built Beside It."""
    binaries = output / "bin"
    extension = ".exe" if os.name == "nt" else ""
    project = output / "product" / plugin
    project.mkdir(parents=True, exist_ok=True)
    stage_file(binaries / f"{plugin}{extension}", project / f"{plugin}{extension}")
    (project / "dokime.toml").write_text(f'[plugin]\n[scripts]\nexecutable = "{plugin}"\n', encoding="utf-8")
    destination = binaries / f"{plugin}.dokime"
    _run(root, [str(binaries / f"dokime{extension}"), "plugin", "bundle", str(project), "--out", str(destination)])
    return destination


def sign(root: Path, profile: str) -> None:
    """Sign Every Built Windows Program in Place; the Script Leaves Them Unsigned Without Credentials."""
    if os.name != "nt":
        return
    output = paths.output(root, "build", profile)
    programs = {path: path.read_bytes() for path in sorted((output / "bin").glob("*.exe"))}
    script = root / "tools/powershell/authenticode.ps1"
    _run(root, ["pwsh", "-NoProfile", "-NonInteractive", "-File", str(script), *map(str, programs)])
    for plugin in policy.config(root).get("release", {}).get("plugins", []):
        program = output / "bin" / f"{plugin['package']}.exe"
        if program in programs and program.read_bytes() != programs[program]:
            bundle(root, output, plugin["package"])


# === Private Functions === #


def _run(root: Path, command: list[str]) -> None:
    subprocess.run(command, cwd=root, check=True, creationflags=spawn_flags(), stdin=sys.stdin, stdout=sys.stderr, stderr=sys.stderr)


# === Entry Point === #

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", choices=("dev", "release"), default="dev")
    sign(Path.cwd(), parser.parse_args().profile)
