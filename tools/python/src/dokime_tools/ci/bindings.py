# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"Run the Bindings Workflow Operation."

# === Imports === #

# Standard Library Imports
import argparse
import subprocess
import sys
from pathlib import Path

# Third Party Imports
# Local Imports
from ..process import spawn_flags

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #

# === Public Functions === #


def run(options: argparse.Namespace) -> int:
    from ..test.archive import install_wheels
    from . import tasks

    # Every Checked-In Generated File Must Match Its Contracts Before the Built Bindings Are Checked.
    status = subprocess.run(
        ["mise", "run", "generate", "--", "--check"],
        check=False,
        stdin=sys.stdin,
        stdout=sys.stdout,
        stderr=sys.stderr,
        creationflags=spawn_flags(),
    ).returncode
    if status:
        return status
    install_wheels(Path.cwd(), options.profile)
    return tasks.main(["check", "--bindings", "--profile", options.profile])


# === Private Functions === #

# === Entry Point === #
