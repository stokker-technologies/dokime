# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***
"Collect Nightly Measurements and Raw Reports"

# === Imports === #

# Standard Library Imports
import json
import math
from pathlib import Path
from xml.etree import ElementTree

# Third Party Imports
# Local Imports
from .. import policy
from ..build import paths
from . import layout

# Type Checking Imports

# === Public Exports === #

# === Constants === #

SCHEMA = "benchmarks.v1"

# === Types === #

# === Classes === #

# === Public Functions === #


def measurements(rows: list[dict], tier: str, revision: str, threshold: float) -> dict:
    """Publish Native Rows in the Shared Harmos Schema; Only Micro Benchmarks Carry a Regression Limit."""
    benchmarks = []
    for row in rows:
        values = [row["value"], *(row[key] for key in ("low", "high", "baseline") if row.get(key) is not None)]
        if not all(isinstance(value, (int, float)) and math.isfinite(value) for value in values):
            raise policy.ToolError(
                f"Collect Release Reports: non-finite benchmark measurement: {row['bench']} {row['case']} {row['metric']}"
            )
        benchmarks.append(
            {
                "tier": tier,
                "platform": paths.target(),
                "bench": row["bench"],
                "case": row["case"],
                "metric": row["metric"],
                "unit": row["unit"],
                "adapter": row.get("adapter"),
                "value": row["value"],
                "low": row.get("low"),
                "high": row.get("high"),
                "samples": row.get("samples"),
                "baseline": row.get("baseline"),
                "revision": revision,
                "threshold_percent": threshold if tier == "micro" else None,
            }
        )
    return {"schema": SCHEMA, "benchmarks": benchmarks}


def identity(row: dict) -> tuple[str, str, str, str, str, str]:
    """The Stable Key of One Published Row Across Runs, Channels and Repositories."""
    return row["tier"], row["platform"], row["bench"], row["case"], row["metric"], row["unit"]


def collect(directory: Path) -> dict:
    """Collect This Run's Downloaded Reports Without Requiring Successful Jobs."""
    source = directory / "target/nightly-reports"
    benchmarks = []
    coverage = []
    tests = {}
    errors = []
    for path in sorted(path for path in source.rglob("*") if path.is_file()):
        if path.is_symlink():
            raise policy.ToolError("Collect Release Reports: nightly reports must not contain linked files")
        try:
            if path.name.startswith("benchmarks-") and path.suffix == ".json":
                benchmarks.extend(json.loads(path.read_text(encoding="utf-8"))["benchmarks"])
            parts = path.relative_to(source).parts
            # Coverage Runs the Same Tests Again.
            if path.name == "junit.xml" and "coverage" not in parts:
                system = next((part for part in parts if part in layout.COLUMNS), "unknown")
                counts = tests.setdefault((system, path.parent.name), {"tests": 0, "failed": 0, "skipped": 0})
                for suite in ElementTree.fromstring(path.read_bytes()).iter("testsuite"):
                    counts["tests"] += int(suite.attrib["tests"])
                    counts["failed"] += int(suite.get("failures", 0)) + int(suite.get("errors", 0))
                    counts["skipped"] += int(suite.get("skipped", 0))
            if path.name == "coverage.xml":
                root = ElementTree.fromstring(path.read_bytes())
                language = next((part for part in parts if part in {"rust", "python"}), "unknown")
                coverage.append(
                    {
                        "language": language,
                        "line_percent": float(root.attrib["line-rate"]) * 100,
                        "report": path.relative_to(source).as_posix(),
                    }
                )
        except (ValueError, KeyError, ElementTree.ParseError) as error:
            errors.append({"report": path.relative_to(source).as_posix(), "error": str(error)})
    identities = [identity(row) for row in benchmarks]
    if len(identities) != len(set(identities)):
        duplicate = next(key for key in identities if identities.count(key) > 1)
        raise policy.ToolError(f"Collect Release Reports: duplicate benchmark identity in nightly reports: {duplicate!r}")
    rows = []
    for (system, suite), counts in sorted(tests.items()):
        rows.append({"system": system, "suite": suite, **counts, "passed": counts["tests"] - counts["failed"] - counts["skipped"]})
    return {"tests": rows, "coverage": coverage, "benchmarks": benchmarks, "errors": errors}


def stage(directory: Path, shared: Path, version: str) -> Path:
    """Write the Measurements of the Release and the Summary Its Notes and Compliance Archive Read."""
    summary = collect(directory)
    index = shared / "benchmarks.json"
    policy.write_json(index, {"schema": SCHEMA, "version": version, "benchmarks": sorted(summary["benchmarks"], key=identity)})
    policy.write_json(shared / "reports.json", summary)
    return index


def regression(row: dict) -> float | None:
    """Percent Above the Baseline; None Without a Positive Baseline to Compare Against."""
    baseline = row["baseline"]
    if baseline is None or baseline <= 0:
        return None
    return (row["value"] - baseline) / baseline * 100


def table(summary: dict, results: dict, url: str) -> str:
    """A Compact Report of Available Measurements and Every Suite Outcome."""
    lines = ["| Result | Measurement |", "|---|---|"]
    for row in summary["coverage"]:
        lines.append(f"| Coverage / {row['language']} | {row['line_percent']:.2f}% |")
    if not summary["coverage"]:
        lines.append("| Coverage | Unavailable; see suite results |")
    for row in summary["benchmarks"]:
        change = regression(row)
        if change is not None and row["threshold_percent"] is not None and change > row["threshold_percent"]:
            name = " / ".join(row[key] for key in ("bench", "case", "metric")).replace("|", "\\|").replace("\n", " ")
            lines.append(f"| Benchmark / {name} | +{change:.1f}% (limit {row['threshold_percent']:g}%) |")
    for row in summary.get("errors", []):
        name = row["report"].replace("|", "\\|")
        lines.append(f"| Report / {name} | Incomplete; raw output retained |")
    for name, job in sorted(results.items()):
        lines.append(f"| Suite / {name} | {job['result']} |")
    lines.append(f"| Run | [Workflow Results]({url}) |")
    return "\n".join(lines)


# === Private Functions === #

# === Entry Point === #
