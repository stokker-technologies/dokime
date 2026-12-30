# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Verify Download Manifest Tests."""

# === Imports === #

# Standard Library Imports
import re
import unittest

# Third Party Imports
# Local Imports
from dokime_tools import policy
from dokime_tools.release import (
    layout,
)

from .environment import isolate_environment
from .release_downloads_fixtures import SETTINGS

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Classes === #


FILES = {
    "windows-x86_64": [
        "dokime-0.1.3-x86_64-pc-windows-msvc-setup.exe",
        "dokime-cli-0.1.3-x86_64-pc-windows-msvc.zip",
        "dokime-cpp-0.1.3-x86_64-pc-windows-msvc.zip",
        "dokime-distribution-0.1.3-x86_64-pc-windows-msvc.zip",
        "dokime-plugins-0.1.3-x86_64-pc-windows-msvc.zip",
    ],
    "linux-x86_64": [
        "dokime-0.1.3-x86_64-unknown-linux-gnu.deb",
        "dokime-0.1.3-x86_64-unknown-linux-gnu.rpm",
        "dokime-cli-0.1.3-x86_64-unknown-linux-gnu.tar.gz",
        "dokime-cpp-0.1.3-x86_64-unknown-linux-gnu.tar.gz",
        "dokime-distribution-0.1.3-x86_64-unknown-linux-gnu.zip",
        "dokime-plugins-0.1.3-x86_64-unknown-linux-gnu.tar.gz",
    ],
    "any": [
        "SHA256SUMS",
        "SHA256SUMS.minisig",
        "benchmarks.json",
        "dokime-compliance-0.1.3.zip",
        "dokime-proto-0.1.3.zip",
        "dokime.schema.json",
        "latest.json",
    ],
}


def uploads(names: dict[str, list[str]]) -> list[dict]:
    return [{"name": name, "path": f"target/release-assets/{system}/{name}"} for system, listed in names.items() for name in listed]


class DownloadTableTests(unittest.TestCase):
    def test_every_upload_has_one_link_under_its_system(self) -> None:
        table = layout.table(SETTINGS, "v0.1.3", uploads(FILES))
        base = "https://github.com/example/dokime/releases/download/v0.1.3/"
        for names in FILES.values():
            for name in names:
                self.assertEqual(table.count(f'href="{base}{name}"'), 1)
        rows = re.sub(r"</?a[^>]*>", "", table).splitlines()
        self.assertEqual(rows[1], "<tr><th></th><th>Windows x64</th><th>Linux x64</th></tr>")
        self.assertEqual(rows[2], "<tr><th>Install</th><td>Setup</td><td>.deb<br>.rpm</td></tr>")
        self.assertEqual(rows[4], "<tr><th>C++ SDK</th><td>.zip</td><td>.tar.gz</td></tr>")
        self.assertEqual(
            rows[7:-1],
            [
                f'<tr><th>{row}</th><td colspan="2">{cell}</td></tr>'
                for row, cell in (
                    ("Checksums", "SHA256SUMS<br>.minisig"),
                    ("Protocol", ".zip"),
                    ("Schemas", "dokime.toml"),
                    ("Benchmarks", ".json"),
                    ("Update Feed", ".json"),
                    ("Compliance", ".zip"),
                )
            ],
        )

    def test_a_system_appears_with_its_first_file_and_empty_rows_are_left_out(self) -> None:
        table = layout.table(SETTINGS, "v0.1.3", uploads({"macos-universal": ["dokime-0.1.3-universal-apple-darwin.dmg"]}))
        self.assertIn("<th>macOS Universal</th>", table)
        self.assertNotIn("Windows", table)
        self.assertNotIn("Plugins", table)

    def test_a_download_without_a_row_is_refused(self) -> None:
        with self.assertRaisesRegex(policy.ToolError, "unexpected.bin"):
            layout.table(SETTINGS, "v0.1.3", uploads({**FILES, "any": ["unexpected.bin"]}))

    def test_gitlab_urls_use_release_permalinks(self) -> None:
        settings = {"product": "dokime", "provider": "gitlab", "project_id": "group/dokime", "api_url": "https://gitlab.example/api/v4"}
        self.assertEqual(
            layout.download_url(settings, "nightly", "SHA256SUMS"),
            "https://gitlab.example/group/dokime/-/releases/nightly/downloads/SHA256SUMS",
        )
        self.assertEqual(layout.page_url(settings, "v0.1.3"), "https://gitlab.example/group/dokime/-/releases/v0.1.3")
        self.assertEqual(layout.page_url(SETTINGS, "v0.1.3"), "https://github.com/example/dokime/releases/tag/v0.1.3")


# === Public Functions === #


def setUpModule() -> None:
    isolate_environment()


# === Private Functions === #

# === Entry Point === #
