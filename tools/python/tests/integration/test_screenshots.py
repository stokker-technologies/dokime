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

            # Nightly Adds the Whole Set to the Open Release Review and Drops Pictures dev No Longer Takes.
            opened = [{"number": 7, "head": {"ref": "release/v0.1.4"}}]
            heads = iter(["a" * 40, "b" * 40])
            commits = []

            def commit(*arguments: object) -> None:
                commits.append(arguments)
                if len(commits) == 1:
                    raise review.Stale("moved")

            with (
                patch("builtins.print"),
                patch.object(review.registry.reviews, "open_releases", side_effect=lambda _settings: opened),
                patch.object(review, "branch_head", side_effect=lambda *_arguments: next(heads)),
                patch.object(review.registry.provider, "document", return_value=[{"path": "docs/screenshots/old-dark.png"}]),
                patch.object(review, "commit_files", side_effect=commit),
            ):
                review.pictures(root, {"provider": "github"})
                opened.clear()
                review.pictures(root, {"provider": "github"})
            # A Refresh in Between Moved the Branch, So the Second Try Commits Onto Its New Head.
            self.assertEqual([arguments[2] for arguments in commits], ["a" * 40, "b" * 40])
            _, branch, _, title, additions, deletions = commits[-1]
            self.assertEqual((branch, title), ("release/v0.1.4", "chore(release): show v0.1.4 in the screenshots"))
            self.assertEqual(len(additions), len(entries) + 1)
            self.assertEqual(deletions, [{"path": "docs/screenshots/old-dark.png"}])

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

    def test_refresh_carries_the_reviews_newer_pictures_and_drops_a_set_that_no_longer_fits(self) -> None:
        temporary = tempfile.TemporaryDirectory()
        try:
            root = Path(temporary.name)
            folder = root / run.FOLDER
            folder.mkdir(parents=True)

            def git(*arguments: str) -> str:
                identity = ["-c", "user.name=Example", "-c", "user.email=example@example.com", "-c", "commit.gpgsign=false"]
                return policy.execute(root, ["git", *identity, *arguments], capture=True).strip()

            def take(picture: str, day: int) -> str:
                (folder / "hero-dark.png").write_text(picture, encoding="utf-8")
                (folder / "manifest.json").write_text(json.dumps([{"captured_at": f"2026-01-0{day}T00:00:00+00:00"}]), encoding="utf-8")
                git("add", "--all")
                git("commit", "--quiet", "--message", picture)
                return git("rev-parse", "HEAD")

            git("init", "--quiet")
            git("remote", "add", "origin", str(root))
            dev = take("dev", 2)
            newer = take("newer", 3)
            older = take("older", 1)
            for head, fits, expected in ((newer, True, "newer"), (newer, False, "dev"), (older, True, "dev"), (None, True, "dev")):
                git("reset", "--quiet", "--hard", dev)
                failure = None if fits else policy.ToolError("missing scene")
                with (
                    self.subTest(expected=expected, fits=fits),
                    patch("builtins.print"),
                    patch.object(review, "branch_head", return_value=head),
                    patch.object(review.screenshots, "check", side_effect=failure),
                ):
                    self.assertEqual(review.carry(root, {"provider": "github"}, "release/v0.1.4"), head)
                    self.assertEqual((folder / "hero-dark.png").read_text(encoding="utf-8"), expected)
                    self.assertEqual(bool(git("diff", "--cached", "--name-only")), expected == "newer")
        finally:
            temporary.cleanup()


# === Public Functions === #

# === Private Functions === #


def png(width: int, height: int) -> bytes:
    def chunk(kind: bytes, payload: bytes) -> bytes:
        return struct.pack(">I", len(payload)) + kind + payload + struct.pack(">I", zlib.crc32(kind + payload))

    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    pixels = zlib.compress((b"\0" + b"\x80\x90\xa0" * width) * height)
    return run.PNG + chunk(b"IHDR", header) + chunk(b"IDAT", pixels) + chunk(b"IEND", b"")


# === Entry Point === #
