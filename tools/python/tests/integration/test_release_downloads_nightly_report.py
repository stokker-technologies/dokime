# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Publish Nightly Benchmark Rows in the Shared Harmos Schema, Even When Jobs Fail."""

# === Imports === #

# Standard Library Imports
import json
import tempfile
import unittest
from pathlib import Path
from unittest import mock

# Third Party Imports
# Local Imports
from dokime_tools.release import reports

from .environment import isolate_environment

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class NightlyReportTests(unittest.TestCase):
    def test_release_inventory_keeps_one_sorted_schema_across_tiers_and_platforms(self) -> None:
        directory_directory = tempfile.TemporaryDirectory()
        try:
            directory = Path(directory_directory.name)
            micro = [
                {"bench": "protocol", "case": "samples/rows_1024/encode", "metric": "time", "unit": "ns", "value": 9.0, "baseline": 8.0}
            ]
            system = [{"bench": "storage", "case": "ingest.2m", "metric": "time", "unit": "s", "value": 1.5, "adapter": "dokime"}]
            for platform in ("linux-x86_64", "windows-x86_64"):
                with mock.patch.object(reports.paths, "target", return_value=platform):
                    for tier, rows in (("micro", micro), ("system", system)):
                        path = directory / "target/nightly-reports" / platform / f"benchmarks-{tier}.json"
                        path.parent.mkdir(parents=True, exist_ok=True)
                        path.write_text(json.dumps(reports.measurements(rows, tier, "a" * 40, 10)))
            for suite, failures in (("unit-rust", 0), ("system-rust", 1)):
                path = directory / f"target/nightly-reports/tests/linux-x86_64/{suite}/junit.xml"
                path.parent.mkdir(parents=True)
                path.write_text(
                    f'<testsuites><testsuite tests="3" failures="{failures}" errors="0" skipped="1"/><testsuite tests="2"/></testsuites>'
                )
            shared = directory / "shared"
            shared.mkdir()
            reports.stage(directory, shared, "0.1.3")
            self.assertEqual(
                json.loads((shared / "reports.json").read_text())["tests"],
                [
                    {"system": "linux-x86_64", "suite": "system-rust", "tests": 5, "failed": 1, "skipped": 1, "passed": 3},
                    {"system": "linux-x86_64", "suite": "unit-rust", "tests": 5, "failed": 0, "skipped": 1, "passed": 4},
                ],
            )
            index = json.loads((shared / "benchmarks.json").read_text())
            self.assertEqual((index["schema"], index["version"]), ("benchmarks.v1", "0.1.3"))
            self.assertEqual(
                [(row["tier"], row["platform"], row["bench"]) for row in index["benchmarks"]],
                [
                    ("micro", "linux-x86_64", "protocol"),
                    ("micro", "windows-x86_64", "protocol"),
                    ("system", "linux-x86_64", "storage"),
                    ("system", "windows-x86_64", "storage"),
                ],
            )
            self.assertEqual([row["threshold_percent"] for row in index["benchmarks"]], [10, 10, None, None])
            self.assertEqual(index["benchmarks"][2]["adapter"], "dokime")
            notes = reports.table(
                json.loads((shared / "reports.json").read_text()), {"bench": {"result": "failure"}}, "https://example.test/run"
            )
            self.assertIn("| Benchmark / protocol / samples/rows_1024/encode / time | +12.5% (limit 10%) |", notes)
            self.assertIn("| Suite / bench | failure |", notes)
            duplicate = directory / "target/nightly-reports/again/benchmarks-system.json"
            duplicate.parent.mkdir(parents=True)
            duplicate.write_text((directory / "target/nightly-reports/linux-x86_64/benchmarks-system.json").read_text())
            with self.assertRaises(reports.policy.ToolError):
                reports.collect(directory)
            for value, baseline in ((float("nan"), 1.0), (1.0, float("inf"))):
                with self.assertRaises(reports.policy.ToolError):
                    reports.measurements([{**micro[0], "value": value, "baseline": baseline}], "micro", "a" * 40, 10)
            for baseline in (None, 0.0, -1.0):
                self.assertIsNone(reports.regression({"value": 9.0, "baseline": baseline}))
        finally:
            directory_directory.cleanup()

    def test_failed_jobs_without_reports_still_produce_assets(self) -> None:
        directory_directory = tempfile.TemporaryDirectory()
        directory = directory_directory.name
        try:
            shared = Path(directory)
            partial = shared / "target/nightly-reports/coverage/python/coverage.xml"
            partial.parent.mkdir(parents=True)
            partial.write_text("<coverage")
            reports.stage(shared, shared, "0.1.3")
            summary = json.loads((shared / "reports.json").read_text())
            self.assertEqual(len(summary["errors"]), 1)
            self.assertEqual(
                json.loads((shared / "benchmarks.json").read_text()), {"schema": "benchmarks.v1", "version": "0.1.3", "benchmarks": []}
            )
        finally:
            directory_directory.cleanup()


# === Public Functions === #


def setUpModule() -> None:
    isolate_environment()


# === Private Functions === #

# === Entry Point === #
