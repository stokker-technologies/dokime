# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""An Observer Follows Device Logs Line by Line Without Rereading Old Output."""

# === Imports === #

# Standard Library Imports
import tempfile
import unittest
from pathlib import Path

# Third Party Imports
# Local Imports
from dokime_sdk.templates import Line, LineFollower

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class LineFollowerStory(unittest.TestCase):
    def test_follower_reads_complete_new_lines_across_rotation_and_new_files(self) -> None:
        directory = Path(self.enterContext(tempfile.TemporaryDirectory()))
        device = directory / "device.log"
        device.write_bytes(b"booted before the step\n")
        follower = LineFollower(directory / "*.log")

        # Output Written Before the Follower Existed Never Counts.
        self.assertEqual(follower.read(), [])

        # Appended Lines Arrive Once; a Partial Line Waits for Its Newline.
        _append(device, b"ready\r\nmeasured 4")
        self.assertEqual(follower.read(), [Line(device, "ready")])
        _append(device, b".2 V\n")
        self.assertEqual(follower.read(), [Line(device, "measured 4.2 V")])
        self.assertEqual(follower.read(), [])

        # A Truncated Log Restarts From Its Beginning.
        device.write_bytes(b"rotated\n")
        self.assertEqual(follower.read(), [Line(device, "rotated")])

        # The Glob Picks Up a Log Created Later and Reads It From the Start.
        second = directory / "second.log"
        second.write_bytes(b"second device online\n")
        self.assertEqual(follower.read(), [Line(second, "second device online")])


# === Public Functions === #

# === Private Functions === #


def _append(path: Path, data: bytes) -> None:
    with path.open("ab") as file:
        file.write(data)


# === Entry Point === #
