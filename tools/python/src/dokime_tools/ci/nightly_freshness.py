# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Decide Whether Nightly Builds: dev Has Moved Since the Published Nightly, and No Earlier Run Builds It."""

# === Imports === #

# Standard Library Imports
import os
import re
import subprocess
from pathlib import Path

# Third Party Imports
# Local Imports
from ..process import spawn_flags

# Type Checking Imports

# === Public Exports === #

# === Constants === #

DEV = "refs/heads/dev"

# === Types === #

# === Classes === #

# === Public Functions === #


def run() -> None:
    from .review import pages

    if os.environ["GITHUB_REF"] != DEV:
        raise ValueError("Prepare Nightly: nightly requires dev")
    # The Published Product Tag Is Also the Documentation-Only Comparison Base.
    base = _published()
    head = os.environ["GITHUB_SHA"]
    build = base != head
    for status in ("in_progress", "queued"):
        runs = pages(f"actions/workflows/nightly.yml/runs?head_sha={head}&status={status}", "workflow_runs")
        if any(int(run["id"]) < int(os.environ["GITHUB_RUN_ID"]) for run in runs):
            build = False
            break
    output = Path(os.environ["GITHUB_OUTPUT"])
    previous = output.read_text(encoding="utf-8") if output.exists() else ""
    output.write_text(previous + f"build={str(build).lower()}\nbase={base}\n", encoding="utf-8", newline="\n")


# === Private Functions === #


def _published() -> str:
    """The Commit Of The Current Nightly Tag; A Missing Tag Is The First Nightly, Other Failures Fail Closed."""
    from .review import request

    result = subprocess.run(
        ["gh", "api", "--include", f"repos/{os.environ['GITHUB_REPOSITORY']}/git/ref/tags/nightly"],
        check=False,
        capture_output=True,
        text=True,
        creationflags=spawn_flags(),
    )
    if result.returncode and not re.search(r"HTTP/\S+ 404", result.stdout) and "HTTP 404" not in result.stderr:
        raise RuntimeError("Prepare Nightly: Tag Lookup Failed; Check GitHub API Access")
    return "" if result.returncode else request("git/ref/tags/nightly")["object"]["sha"]


# === Entry Point === #
