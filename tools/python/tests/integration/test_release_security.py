# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Verify the Security Section of a Release"""

# === Imports === #

# Standard Library Imports
import tempfile
import unittest
from pathlib import Path
from unittest import mock

# Third Party Imports
# Local Imports
from dokime_tools import policy
from dokime_tools.release import sbom, security

from .environment import isolate_environment

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


def report(*findings: tuple[str, str, str]) -> dict:
    rows = [
        {"advisory": {"id": identifier, "title": title}, "package": {"name": name, "version": "1.0.0"}}
        for identifier, name, title in findings
    ]
    return {"vulnerabilities": {"list": rows}}


class SecurityTests(unittest.TestCase):
    def changelog(self, before: dict, now: dict, accepted: list[dict]) -> str:
        with (
            tempfile.TemporaryDirectory() as directory,
            mock.patch.object(policy, "execute", return_value="v0.1.2\n"),
            mock.patch.object(security, "audit", return_value=before),
            mock.patch.object(security, "notes", return_value="## [0.1.3] - 2026-11-08\n\n### Added\n\n- A feature (#1)\n"),
            mock.patch.object(sbom, "exceptions", return_value={"advisory": accepted}),
        ):
            return security.changelog(Path(directory), "v0.1.3", now)

    def test_fixed_and_open_vulnerabilities_come_first(self) -> None:
        bundler = ("RUSTSEC-3", "rsa", "A key can leak")
        gone = ("RUSTSEC-1", "zbus", "A message can cut a program off")
        here = ("RUSTSEC-2", "tls", "A handshake can hang")
        accepted = [{"id": "RUSTSEC-3", "package": "rsa", "version": "1.0.0", "affects_product": False}]
        text = self.changelog(report(gone, gone, bundler), report(here, bundler), accepted)
        self.assertEqual(
            text,
            "### Security\n\n"
            "- Update zbus: A message can cut a program off ([RUSTSEC-1](https://rustsec.org/advisories/RUSTSEC-1))\n"
            "- Still open in tls 1.0.0: A handshake can hang ([RUSTSEC-2](https://rustsec.org/advisories/RUSTSEC-2))\n\n"
            "### Added\n\n- A feature (#1)\n",
        )

    def test_a_clean_release_says_so(self) -> None:
        self.assertTrue(self.changelog(report(), report(), []).startswith("### Security\n\nNone to report.\n\n### Added"))

    def test_only_a_matching_exception_accepts_a_vulnerability(self) -> None:
        found = report(("RUSTSEC-1", "zbus", "Title"), ("RUSTSEC-2", "rsa", "Title"))
        accepted = {"advisory": [{"id": "RUSTSEC-2", "package": "rsa", "version": "1.0.0"}]}
        with mock.patch.object(sbom, "exceptions", return_value=accepted):
            self.assertEqual(security.unaccepted(Path(), found), ["zbus 1.0.0: RUSTSEC-1"])


# === Public Functions === #


def setUpModule() -> None:
    isolate_environment()


# === Private Functions === #

# === Entry Point === #
