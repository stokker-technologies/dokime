# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Own One Plugin Process and Run a Native Story After Its Readiness Event."""

# === Imports === #

# Standard Library Imports
import os
import runpy
import subprocess
import sys
import tempfile
import time
from pathlib import Path

# isort: split

# Third Party Imports

# isort: split

# Local Imports
from dokime_tools.process import spawn_flags

# Type Checking Imports

# === Public Exports === #

# === Constants === #

ROOT = Path(__file__).resolve().parents[4]
STORY = ROOT / "target/cp/tests/tests" / ("dokime-host-journey.exe" if os.name == "nt" else "dokime-host-journey")

# === Types === #

# === Classes === #

# === Public Functions === #


def main() -> None:
    command = runpy.run_path(str(ROOT / "sdk/python/tests/support/host.py"))["Host"].fixture("dokime")
    with tempfile.TemporaryDirectory() as folder:
        # The Command Comes From PATH, and Its Folders Land Where This Test Can See Them.
        environment = {**os.environ, "TMP": folder, "TEMP": folder, "TMPDIR": folder}

        def run(*arguments: str, path: str) -> subprocess.CompletedProcess[str]:
            return subprocess.run(
                [STORY, *arguments],
                env={**environment, "PATH": path},
                stdin=subprocess.DEVNULL,
                capture_output=True,
                text=True,
                timeout=240,
                creationflags=spawn_flags(),
            )

        def folders() -> list[Path]:
            return list(Path(folder).glob("dokime-throwaway-*"))

        missing = run("abandon", path=folder)
        assert "Start Test Host: Put the dokime Command on PATH" in missing.stderr, missing

        # A Killed Test's Host Ends With It, So Its Folder Can Be Deleted; Whoever Comes First Deletes It, the Host or the Next One.
        path = os.pathsep.join([str(command.parent), os.environ["PATH"]])
        killed = run("abandon", path=path)
        assert killed.returncode == 3, killed
        story = run(path=path)
        print(story.stdout, story.stderr, file=sys.stderr)
        assert story.returncode == 0
        deadline = time.monotonic() + 30
        while folders() and time.monotonic() < deadline:
            time.sleep(0.05)
        assert not folders(), folders()


# === Private Functions === #

# === Entry Point === #

if __name__ == "__main__":
    main()
