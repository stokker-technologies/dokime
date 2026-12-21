# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"Benchmark Reporting and Refusal Preservation"

# === Imports === #

# Standard Library Imports
import json
import os
import subprocess
import sys
import tempfile
import unittest
from itertools import product
from pathlib import Path
from unittest.mock import patch

# Third Party Imports
# Local Imports
import dokime_tools.build.bench
import dokime_tools.process
import dokime_tools.test.scratch
from dokime_tools.ci import tasks
from dokime_tools.test import benchmark, lanes, policy, report

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class BenchmarkTests(unittest.TestCase):
    def test_storage_build_requires_the_report_before_compilation(self) -> None:
        temporary_directory = tempfile.TemporaryDirectory()
        try:
            directory = Path(temporary_directory.name)
            template = directory / "target/generated/report/report.html"

            def generate() -> None:
                template.parent.mkdir(parents=True)
                template.write_bytes(b"report template")

            def compile(root: Path, extra: list[str], selection: tuple[str, ...]) -> Path:
                self.assertEqual(template.read_bytes(), b"report template")
                self.assertEqual(root, directory)
                self.assertEqual(extra, ["--timings"])
                self.assertEqual(selection, ("--package", "dokime-benches", "--bench", "storage"))
                return directory / "compiler.json"

            with (
                patch.object(dokime_tools.build.bench.Path, "cwd", return_value=directory),
                patch.object(dokime_tools.build.bench.sys, "argv", ["bench", "--binary", "storage", "--", "--timings"]),
                patch.object(dokime_tools.build.bench.report, "generate", side_effect=generate) as prepare,
                patch.object(dokime_tools.build.bench, "build", side_effect=compile) as build,
            ):
                dokime_tools.build.bench.main()
                template.unlink()
                prepare.side_effect = ValueError("generation failed")
                build.reset_mock()
                self.assertRaises(ValueError, dokime_tools.build.bench.main)
                build.assert_not_called()
        finally:
            temporary_directory.cleanup()

    def test_once_preserves_benchmark_selection_and_does_not_promote_baselines(self) -> None:
        with (
            patch.object(tasks.transport, "receive"),
            patch.dict(os.environ, {"COMPILER_CACHE_BACKEND": ""}),
            patch.object(tasks.subprocess, "run", return_value=subprocess.CompletedProcess([], 7)) as execute,
        ):
            for binary, tier in (("protocol", "micro"), ("storage", "system")):
                self.assertEqual(tasks.main(["bench", "--binary", binary, "--tier", tier, "--once", "--select", "window"]), 7)
                command = execute.call_args.args[0]
                self.assertEqual(command[:4], ["mise", "run", f"bench:rust:{tier}", "--"])
                self.assertIn("--once", command)
                self.assertEqual(command[command.index("--select") + 1], "window")
                self.assertNotIn("--refresh-baseline", command)
            execute.reset_mock()
            self.assertRaises(SystemExit, tasks.main, ["bench", "--binary", "storage", "--once", "--refresh-baseline"])
            execute.assert_not_called()

    def test_lanes_reclaim_child_scratch_and_keep_failure_reports(self) -> None:
        script = (
            "import json, os, pathlib, sys, tempfile; "
            "root = pathlib.Path(tempfile.gettempdir()); "
            "pathlib.Path(tempfile.mkdtemp(prefix='dokime-evidence-')).joinpath('rows').write_bytes(b'evidence'); "
            "tempfile.NamedTemporaryFile(prefix='dokime-output-', delete=False).close(); "
            "report = pathlib.Path(sys.argv[1]); "
            "report.with_name('scratch.json').write_text(json.dumps({'root': str(root)})); "
            'report.write_text(\'<testsuites><testsuite><testcase file="tests/system/capture.py" name="capture">\' + '
            "('<failure/>' if sys.argv[2] == '1' else '') + '</testcase></testsuite></testsuites>'); "
            "os._exit(int(sys.argv[2]))"
        )
        temporary_directory = tempfile.TemporaryDirectory()
        temporary = temporary_directory.name
        try:
            directory = Path(temporary)
            cases = [*product(("rust", "python"), policy.CATEGORIES), ("rust", "coverage"), ("python", "coverage")]
            for language, category in cases:
                for failed in (False, True):
                    key = f"{category}-{language}"
                    scratch = directory / f"{category}-{language}-{int(failed)}"
                    scratch.mkdir()
                    junit = scratch / "junit.xml"
                    lane = lanes.record(
                        directory,
                        key,
                        category,
                        language,
                        ".",
                        "dev",
                        [sys.executable, "-c", script, str(junit), str(int(failed))],
                        directory,
                        {**os.environ, "DOKIME_KEEP_EVIDENCE": "0", lanes.COVERAGE_VARIABLE: "1" if category == "coverage" else "0"},
                        junit,
                        scratch,
                    )
                    destination = report.location(directory, "dev", key)
                    native_root = Path(json.loads((destination / "scratch.json").read_text())["root"])
                    self.assertFalse(native_root.exists())
                    self.assertEqual(lane["outcome"], "failed" if failed else "passed")
                    self.assertTrue((destination / "junit.xml").is_file())
        finally:
            temporary_directory.cleanup()

    def test_native_child_scratch_is_reclaimed_after_success_and_failure(self) -> None:
        original = dict(os.environ)
        script = (
            "import os, pathlib, tempfile; "
            "root = pathlib.Path(tempfile.mkdtemp(prefix='dokime-evidence-')); "
            "(root / 'rows').write_bytes(b'evidence'); "
            "tempfile.NamedTemporaryFile(prefix='dokime-output-', delete=False).close(); "
            "print(root.parent, flush=True); os._exit(0)"
        )
        temporary_directory = tempfile.TemporaryDirectory()
        temporary = temporary_directory.name
        try:
            reports = Path(temporary) / "reports"
            for failed in (False, True):
                try:
                    scratch_root = dokime_tools.test.scratch.Root(original, reports)
                    try:
                        environment = scratch_root.environment
                        child = subprocess.run([sys.executable, "-c", script], env=environment, capture_output=True, text=True, check=True)
                        root = Path(child.stdout.strip())
                        self.assertTrue(any(root.glob("dokime-evidence-*")))
                        self.assertTrue(any(root.glob("dokime-output-*")))
                        if failed:
                            raise ValueError("failed storage run")
                    finally:
                        scratch_root.close()
                except ValueError:
                    self.assertTrue(failed)
                self.assertFalse(root.exists())
                self.assertFalse(reports.exists())
            scratch_root = dokime_tools.test.scratch.Root({**original, "DOKIME_KEEP_EVIDENCE": "1"}, reports)
            try:
                environment = scratch_root.environment
                child = subprocess.run([sys.executable, "-c", script], env=environment, capture_output=True, text=True, check=True)
                root = Path(child.stdout.strip())
            finally:
                scratch_root.close()
            self.assertFalse(root.exists())
            self.assertTrue(any(reports.rglob("dokime-evidence-*")))
            self.assertTrue(any(reports.rglob("dokime-output-*")))
        finally:
            temporary_directory.cleanup()
        self.assertEqual(dict(os.environ), original)

    def test_failed_preflight_does_not_publish_cached_measurements(self) -> None:
        temporary_directory = tempfile.TemporaryDirectory()
        temporary = temporary_directory.name
        try:
            root = Path(temporary)
            previous = root / "target/benchmarks/benchmarks-system-storage.json"
            previous.parent.mkdir(parents=True)
            previous.write_text(json.dumps({"benchmarks": [{"name": "previous"}]}))
            with (
                patch.object(policy, "load"),
                patch.object(lanes, "preflight", side_effect=policy.TestError("missing")),
                self.assertRaises(policy.TestError),
            ):
                benchmark.run(root, "system", False, [], binary="storage")
            self.assertFalse(previous.exists())
        finally:
            temporary_directory.cleanup()


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
