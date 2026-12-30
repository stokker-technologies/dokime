# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"Invoke the Built CLI on Its Matching Local Distribution Kit."

# === Imports === #

# Standard Library Imports
import argparse
import json
import subprocess
import sys
from pathlib import Path

# Third Party Imports
# Local Imports
from dokime_tools.build import paths
from dokime_tools.process import spawn_flags

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #

# === Public Functions === #


def package(root: Path, profile: str) -> None:
    source = paths.output(root, "build", profile) / "product/distribution"
    kit = json.loads((source / "distribution.json").read_text(encoding="utf-8"))
    windows = "windows" in kit["target"]
    formats = "nsis" if windows else "dmg" if "darwin" in kit["target"] else "deb,rpm"
    command = [
        str(source / "bin" / ("dokime.exe" if windows else "dokime")),
        "installer",
        "package",
        "--manifest",
        str(root / "installer.toml"),
        "--artifacts",
        str(source),
        "--output",
        str(paths.output(root, "package", profile) / "rust"),
        "--format",
        formats,
    ]
    subprocess.run(
        command,
        cwd=root,
        check=True,
        creationflags=spawn_flags(),
        stdin=sys.stdin,
        stdout=sys.stdout,
        stderr=sys.stderr,
    )


# === Private Functions === #

# === Entry Point === #

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", choices=("dev", "release"), default="dev")
    package(Path.cwd(), parser.parse_args().profile)
