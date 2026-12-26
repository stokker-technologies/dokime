# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Own Test Coverage Operations."""

# === Imports === #

# Standard Library Imports
import os
from collections.abc import Sequence
from pathlib import Path

# Third Party Imports
# Local Imports
from ..build import paths
from . import archive, execution, lanes, nextest, policy, pytest, report

# Type Checking Imports

# === Public Exports === #

# === Constants === #


# === Types === #

# === Classes === #

# === Public Functions === #


def run(
    directory: Path,
    language: str,
    category: str | None,
    project: str,
    profile: str,
    extra: Sequence[str],
) -> int:
    """Instrumented lane over one layer, or every layer when no category is given."""
    rules = policy.load(directory)
    key = f"coverage-{category}-{language}" if category else f"coverage-{language}"
    lanes.preflight(directory, category, language, profile)
    scratch_directory = lanes.prepare_scratch(directory, key, profile)
    scratch = scratch_directory.path
    try:
        categories = [category] if category else list(policy.CATEGORIES)
        cobertura = scratch / "coverage.xml"
        environment = dict(os.environ, **{lanes.COVERAGE_VARIABLE: "1"})

        # Instrumented Runs: One Process per Python Layer, as the Plain Lanes Run Them, Added Into One Report
        runs: list[tuple[str, str, list[str], Path]] = []
        if language == "rust":
            deadline = max(rules.deadline(name, coverage=True) for name in categories)
            binaries = archive.binaries(directory, profile)
            names = sorted(set(binaries.values()))
            # The C# and C++ Plugins Are Not Among the Fixtures This Job Receives.
            exclusion = ["-E", "not (test(csharp_plugin) or test(cpp_plugin))"]
            expression, rest = nextest.selection(category, [*extra, *exclusion], names)
            measured = nextest.overrides(rules, category, coverage=True, binaries=binaries)
            configuration = scratch / "nextest.toml"
            store = str(scratch / "store")
            configuration.write_text(nextest.config(store, deadline, measured), encoding="utf-8")
            junit = scratch / "store" / nextest.PROFILE / "junit.xml"
            runs.append((key, category or "coverage", nextest.coverage(profile, configuration, expression, rest), junit))
            cwd = directory
        elif language == "python":
            cwd = directory / project
            for name in categories:
                if not (cwd / "tests" / name).is_dir():
                    continue
                junit = scratch / name / "junit.xml"
                arguments = [*extra, *pytest.coverage(cwd, cobertura), "--cov-append"]
                command = pytest.run(cwd, f"tests/{name}", rules.deadline(name, coverage=True), junit, arguments)
                runs.append((f"coverage-{name}-{language}", name, command, junit))
            environment = {
                **pytest.environment(directory),
                lanes.COVERAGE_VARIABLE: "1",
                "COVERAGE_FILE": str(scratch / "coverage.data"),
            }
        else:
            raise policy.TestError("Run Coverage Tests: coverage is measured for rust and python")

        environment["TEST_PROFILE"] = profile
        if language == "python" and category in (None, "system"):
            environment["HARMOS_CONFORMANCE_FIXTURE"] = str(paths.output(directory, "build", profile) / "fixtures/host/python/conformance")
            environment["HARMOS_CONFORMANCE_HOST"] = str(
                paths.output(directory, "build", profile) / "fixtures/host" / f"harmos-conformance{'.exe' if os.name == 'nt' else ''}"
            )
        environment.pop("TEST_REPORT_DIR", None)
        passed = True
        for name, layer, command, junit in runs:
            lane = lanes.record(directory, name, layer, language, project, profile, command, cwd, environment, junit, scratch)
            passed = lane["outcome"] == "passed" and passed
        if language == "rust" and execution.execute(nextest.report(profile, cobertura), directory, environment) != 0:
            passed = False
        if not cobertura.is_file():
            raise policy.TestError(f"Run Coverage Tests: {key}: no coverage report was written")
        report.write(
            report.location(directory, profile, key) / "coverage.xml",
            cobertura.read_text(encoding="utf-8"),
        )
        return 0 if passed else 1
    finally:
        scratch_directory.close()


# === Private Functions === #

# === Entry Point === #
