# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Published Screenshot Set Validation"""

# === Imports === #

# Standard Library Imports
import json
import struct
import tempfile
import unittest
import zlib
from pathlib import Path
from unittest.mock import patch

# Third Party Imports
# Local Imports
from dokime_tools import policy
from dokime_tools.release import review
from dokime_tools.screenshots import run

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class ScreenshotSet(unittest.TestCase):
    def test_published_set_rejects_missing_corrupt_and_inconsistent_assets(self) -> None:
        temporary_directory = tempfile.TemporaryDirectory()
        temporary = temporary_directory.name
        try:
            root = Path(temporary)
            folder = root / run.FOLDER
            folder.mkdir(parents=True)
            entries = []
            for scene in run.SCENES:
                for theme in run.THEMES:
                    image = f"{scene}-{theme}.png"
                    data = png(320, 200)
                    (folder / image).write_bytes(data)
                    entries.append(
                        {
                            "image": image,
                            "scene": scene,
                            "theme": theme,
                            "size": {"width": 320, "height": 200},
                            "revision": "1234567890abcdef" * 2 + "12345678",
                            "captured_at": "2026-01-01T00:00:00+00:00",
                        }
                    )
            manifest = folder / "manifest.json"
            manifest.write_text(json.dumps(entries), encoding="utf-8")
            target = folder / "hero-light.png"
            original = target.read_bytes()

            # A Published Release Proposes Its Pictures to dev, Unless They Already Show It.
            commands = []
            staged = ["docs/screenshots/hero-light.png", ""]

            def execute(_directory: Path, command: list[str], **_options: object) -> str:
                commands.append(command)
                return staged.pop(0) if command[:2] == ["git", "diff"] else ""

            with (
                patch("builtins.print"),
                patch.object(review.context, "release_tag", return_value="v0.1.4"),
                patch.object(review, "commit_review") as commit,
                patch.object(policy, "execute", side_effect=execute),
            ):
                review.pictures(root, {})
                review.pictures(root, {})
            commit.assert_called_once_with(root, {}, "chore/v0.1.4-screenshots", "chore(release): show v0.1.4 in the screenshots")
            self.assertEqual([command[2] for command in commands if command[0] == "gh"], ["create", "merge"])

            # Validate Offline And Refuse Broken Image Contents.
            with patch.object(policy, "execute", side_effect=AssertionError("offline validation launched a process")):
                run.check(folder)
                target.unlink()
                with self.assertRaises(policy.ToolError):
                    run.check(folder)
                for invalid in (original[:-7], b"not a PNG", png(160, 100), original[:40] + b"broken" + original[46:]):
                    target.write_bytes(invalid)
                    with self.assertRaises(policy.ToolError):
                        run.check(folder)
                target.write_bytes(original)

                # Refuse Duplicate, Missing And Inconsistent Metadata.
                for invalid in (
                    entries[:-1],
                    entries + [entries[0]],
                    [{**entries[0], "theme": "sepia"}, *entries[1:]],
                    [{**entries[0], "size": {"width": 1, "height": 1}}, *entries[1:]],
                ):
                    manifest.write_text(json.dumps(invalid), encoding="utf-8")
                    with self.assertRaises(policy.ToolError):
                        run.check(folder)
                manifest.write_text(json.dumps(entries), encoding="utf-8")
                (folder / "old-scene.png").write_bytes(original)
                with self.assertRaises(policy.ToolError):
                    run.check(folder)
                (folder / "old-scene.png").unlink()
                run.check(folder)
        finally:
            temporary_directory.cleanup()


# === Public Functions === #

# === Private Functions === #


def png(width: int, height: int) -> bytes:
    def chunk(kind: bytes, payload: bytes) -> bytes:
        return struct.pack(">I", len(payload)) + kind + payload + struct.pack(">I", zlib.crc32(kind + payload))

    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    pixels = zlib.compress((b"\0" + b"\x80\x90\xa0" * width) * height)
    return run.PNG + chunk(b"IHDR", header) + chunk(b"IDAT", pixels) + chunk(b"IEND", b"")


# === Entry Point === #
