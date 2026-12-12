# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Run One Benchmark Tier And Publish Its Rows In The Shared Harmos Schema."""

# === Imports === #

# Standard Library Imports
import hashlib
import importlib.util
import json
import math
import os
import platform
import shutil
import sys
import time
from collections.abc import Sequence
from pathlib import Path

# Third Party Imports
# Local Imports
import dokime_tools.policy
import dokime_tools.test.desktop

from ..build import paths
from ..release import reports
from . import archive, credentials, desktop_bench, execution, lanes, policy, report, scratch

# Type Checking Imports

# === Public Exports === #

# === Constants === #

CRITERION = report.BENCHMARKS / "criterion"
BASELINE = "dev"
# System Benchmarks Live In The Root Benchmark Crate; The Desktop Bench Stays Beside The Frontend It Instruments.
SYSTEM = Path("benches/Cargo.toml")
DESKTOP = "desktop"
TIERS = ("micro", "system")

# === Types === #

# === Classes === #

# === Public Functions === #


def run(directory: Path, tier: str, refresh: bool, extra: Sequence[str], binary: str | None = None) -> int:
    """Measure One Tier; Micro Rows Compare With The `dev` Baseline, System Rows Are Published As A Trend."""
    rules = policy.load(directory)
    name = f"benchmarks-{tier}-{binary}.json" if binary else f"benchmarks-{tier}.json"
    # A Run That Cannot Start Must Not Leave an Older Report to Be Published.
    (directory / report.BENCHMARKS / name).unlink(missing_ok=True)
    lanes.preflight(directory, tier, "rust", "bench")
    identity = {
        "platform": [sys.platform, platform.machine(), platform.platform(), platform.processor()],
        "runner": os.environ.get("RUNNER_NAME", os.environ.get("CI_RUNNER_ID", platform.node())),
        "profile": "bench",
        "arguments": list(extra),
        "rustc": archive._toolchain(directory),
    }
    rows, status = rust(directory, tier, refresh, extra, identity, binary)
    revision = os.environ.get("GITHUB_SHA") or dokime_tools.policy.execute(directory, ["git", "rev-parse", "HEAD"], capture=True).strip()
    document = reports.measurements(rows, tier, revision, rules.bench_regression_percent)
    dokime_tools.policy.write_json(directory / report.BENCHMARKS / name, document)
    if not rows and "--test" not in extra:
        raise policy.TestError(f"Run Benchmark Tests: no {tier} benchmark produced results")
    for row in document["benchmarks"]:
        if row["baseline"] is None or row["threshold_percent"] is None:
            continue
        change = (row["value"] - row["baseline"]) / row["baseline"] * 100
        if math.isfinite(change) and change > row["threshold_percent"]:
            print(f"benchmark regression: {row['bench']} {row['case']}: {change:.1f}%")
    print(f"bench {tier}: {len(rows)} rows; see {report.BENCHMARKS}")
    return 0 if status == 0 else 1


def rust(
    directory: Path, tier: str, refresh: bool, extra: Sequence[str], identity: dict, binary: str | None = None
) -> tuple[list[dict], int]:
    messages = paths.output(directory, "build", "bench") / "bench/compiler.json"
    if not messages.is_file():
        raise policy.TestError("Run Benchmark Tests: missing benchmark compiler metadata; run mise run build -- --artifact bench first")
    archive.fixtures(directory, "bench", [messages.relative_to(directory).as_posix()])
    compatibility = baseline_identity(identity)
    rows: list[dict] = []
    status = 0
    executed = False
    for line in messages.read_text(encoding="utf-8").splitlines():
        message = json.loads(line) if line.startswith("{") else {}
        target = message.get("target", {})
        name = target.get("name", "")
        if not (message.get("reason") == "compiler-artifact" and "bench" in target.get("kind", []) and message.get("executable")):
            continue
        manifest = Path(message["manifest_path"])
        if (manifest == SYSTEM or name == DESKTOP) != (tier == "system") or binary not in (None, name):
            continue
        executed = True
        owner = manifest.parent / name
        if manifest.is_absolute() or ".." in owner.parts:
            raise policy.TestError("Run Benchmark Tests: benchmark owner escapes the repository")
        home = report.native_directory(directory, CRITERION / compatibility / owner)
        _refuse_links(home)
        baselines = criterion_baselines(home) if tier == "micro" else {}
        output = home / "rows.jsonl"
        output.unlink(missing_ok=True)
        since = time.time()
        environment = dict(os.environ, CRITERION_HOME=str(home.resolve()), BENCH_OUTPUT=str(output.resolve()))
        environment.pop("TEST_REPORT_DIR", None)
        environment.pop("DOKIME_TEST_TRACE_DIR", None)
        environment.update(_plugins(directory) if name == "plugins" else {})
        if "--test" in extra:
            # One Measurement per Selected Case, Printed Instead of Estimated.
            environment["DOKIME_BENCH_ONCE"] = "1"
        command = [str(directory / message["executable"]), "--bench"]
        if tier == "micro":
            command += ["--baseline-lenient", BASELINE]
        observations = home / "desktop"
        if name == DESKTOP:
            observations.mkdir(exist_ok=True)
            for diagnostic in ("observations.json", "completion.json", "host-shutdown.json"):
                (observations / diagnostic).unlink(missing_ok=True)
            shutil.copyfile(paths.output(directory, "build", "bench") / "fixtures/stamp.json", observations / "fixture-stamp.json")
        if tier == "micro":
            code, peak = execution.measure([*command, *extra], directory / manifest.parent, environment, output=home / "run.log")
        else:
            code, peak = _system(directory, [*command, *extra], directory / manifest.parent, environment, home, desktop=name == DESKTOP)
        status = status or code
        _refuse_links(home)
        for path in sorted(home.rglob("new/estimates.json")):
            if path.stat().st_mtime < since:
                continue
            benchmark = json.loads(path.with_name("benchmark.json").read_text(encoding="utf-8"))
            median = json.loads(path.read_text(encoding="utf-8"))["median"]
            key = path.parent.parent
            rows.append(
                {
                    "bench": name,
                    "case": benchmark.get("full_id", key.name),
                    "metric": "time",
                    "unit": "ns",
                    "value": median["point_estimate"],
                    "low": median["confidence_interval"]["lower_bound"],
                    "high": median["confidence_interval"]["upper_bound"],
                    "baseline": baselines.get(key),
                }
            )
            if code == 0 and tier == "micro" and (refresh or key not in baselines):
                shutil.copytree(path.parent, key / BASELINE, dirs_exist_ok=True)
        if output.is_file():
            rows.extend({"bench": name, **json.loads(entry)} for entry in output.read_text(encoding="utf-8").splitlines() if entry)
        if name == DESKTOP and (observations / "observations.json").is_file():
            rows.extend({"bench": name, **row} for row in desktop_bench.rows(observations / "observations.json"))
        if tier == "system" and peak is not None:
            rows.append({"bench": name, "case": "process", "metric": "resident_peak", "unit": "bytes", "value": peak})
    if not executed:
        raise policy.TestError("Run Benchmark Tests: no native benchmark executable matched the selection")
    return rows, status


def baseline_identity(identity: dict) -> str:
    """Partition Baselines by Platform, Toolchain and Arguments, Independently of Runner Replacement."""
    compatible = {key: value for key, value in identity.items() if key not in {"runner", "platform"}}
    compatible["platform"] = identity.get("platform", [])[:2]
    return hashlib.sha256(json.dumps(compatible, sort_keys=True).encode()).hexdigest()


def criterion_baselines(home: Path) -> dict[Path, float]:
    medians = {}
    for path in home.rglob(f"{BASELINE}/estimates.json") if home.is_dir() else []:
        try:
            median = json.loads(path.read_text(encoding="utf-8"))["median"]["point_estimate"]
        except (OSError, ValueError, KeyError, TypeError):
            continue
        if not isinstance(median, bool) and isinstance(median, (int, float)) and math.isfinite(median) and median > 0:
            medians[path.parent.parent] = median
    return medians


# === Private Functions === #


def _system(
    directory: Path, command: list[str], cwd: Path, environment: dict[str, str], home: Path, *, desktop: bool
) -> tuple[int, int | None]:
    """System Benches Run Real Hosts in Reclaimed Scratch: the Desktop With a Display, the Rest With a Private Credential Store."""
    root = scratch.Root(environment, home / ("desktop" if desktop else "scratch"))
    try:
        if desktop:
            display = dokime_tools.test.desktop.Environment(directory, root.environment)
            try:
                return execution.measure(command, cwd, root.environment, output=home / "run.log")
            finally:
                display.close()
        store = credentials.Store(root.environment)
        try:
            return execution.measure(command, cwd, store.environment, output=home / "run.log")
        finally:
            store.close()
    finally:
        root.close()


def _plugins(directory: Path) -> dict[str, str]:
    """Name the Thermal Plugin Built in Each SDK; the Bench Measures Every Named One."""
    suffix = ".exe" if os.name == "nt" else ""
    bench = paths.output(directory, "build", "bench") / "fixtures/host"
    external = paths.output(directory, "build", os.environ.get("TEST_PROFILE", os.environ.get("CI_PROFILE", "dev"))) / "fixtures/host"
    executables = {
        "rust": bench / f"dokime-rust-thermal{suffix}",
        "python": Path(sys.executable) if importlib.util.find_spec("thermal_example") is not None else None,
        "csharp": external / "csharp" / f"dokime-system-story{suffix}",
        "cpp": external / f"dokime-system-suite{suffix}",
    }
    if not executables["rust"].is_file():
        raise policy.TestError("Run Benchmark Tests: build the reference plugin with mise run build -- --artifact bench --binary plugins")
    archive.fixtures(directory, "bench", [executables["rust"].relative_to(directory).as_posix()])
    return {f"DOKIME_BENCH_{language.upper()}": str(path) for language, path in executables.items() if path is not None and path.is_file()}


def _refuse_links(home: Path) -> None:
    if any(path.is_symlink() or path.is_junction() for path in home.rglob("*")):
        raise policy.TestError("Run Benchmark Tests: native benchmark files must not be linked")


# === Entry Point === #
