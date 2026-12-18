# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Prepare Desktop SDK Fixtures From Matching Product Bytes"""

# === Imports === #

# Standard Library Imports
import argparse
import json
import os
import shutil
import subprocess
import sys

# Third Party Imports
# Local Imports
import dokime_tools.test.policy
from dokime_tools.build import configuration, paths
from dokime_tools.process import spawn_flags
from dokime_tools.test import archive

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #

# === Public Functions === #


def build(profile: str) -> None:
    root = configuration.ROOT
    extension = ".exe" if os.name == "nt" else ""
    output = paths.output(root, "build", profile) / "fixtures/desktop"
    output.mkdir(parents=True, exist_ok=True)

    # Stage the Command-Line Tool the Host Fixtures Staged From the Test Archive.
    cli = paths.output(root, "build", profile) / "fixtures/host" / f"dokime{extension}"
    if not cli.is_file():
        raise ValueError(f"Build Desktop Fixtures: Run build:host-fixtures --profile {profile} --language rust First: {cli}")
    shutil.copy2(cli, output / cli.name)

    # Bundle the Shared SDK Fixture and the OBC Plugin With the Staged Command-Line Tool.
    for name, bundle in (("dokime-rust-thermal", "thermal.dokime"), ("plugin-obc", "plugin-obc.dokime")):
        executable = paths.output(root, "build", profile) / "fixtures/host" / f"{name}{extension}"
        project = output / "projects" / bundle.removesuffix(".dokime")
        project.mkdir(parents=True, exist_ok=True)
        shutil.copy2(executable, project / executable.name)
        (project / "dokime.toml").write_text(f'[plugin]\n[scripts]\nexecutable = "{name}"\n', encoding="utf-8")
        (output / bundle).unlink(missing_ok=True)
        result = subprocess.run(
            [str(cli), "plugin", "bundle", str(project), "--out", str(output / bundle)],
            cwd=root,
            check=False,
            text=True,
            creationflags=spawn_flags(),
            stdin=sys.stdin,
            stdout=sys.stdout,
            stderr=subprocess.PIPE,
        )
        print(result.stderr, end="", file=sys.stderr, flush=True)
        result.check_returncode()

    # Extend the Tests Fixture Inventory
    stamp = paths.output(root, "build", profile) / "fixtures/stamp.json"
    record = json.loads(stamp.read_text(encoding="utf-8")) if stamp.is_file() else {"files": {}, "metadata": {}}
    files = [*record["files"], *(path.relative_to(root).as_posix() for path in output.rglob("*") if path.is_file())]
    archive.stamp(root, profile, files, record["metadata"])


# === Private Functions === #

# === Entry Point === #

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", choices=dokime_tools.test.policy.PROFILES, default="dev")
    build(parser.parse_args().profile)
