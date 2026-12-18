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
import zipfile
from pathlib import Path
from xml.etree import ElementTree

# Third Party Imports
# Local Imports
from .. import policy
from ..build import paths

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


def collect(directory: Path) -> tuple[dict, list[Path]]:
    """Collect This Run's Downloaded Reports Without Requiring Successful Jobs."""
    source = directory / "target/nightly-reports"
    benchmarks = []
    coverage = []
    errors = []
    files = sorted(path for path in source.rglob("*") if path.is_file())
    for path in files:
        if path.is_symlink():
            raise policy.ToolError("Collect Release Reports: nightly reports must not contain linked files")
        try:
            if path.name.startswith("benchmarks-") and path.suffix == ".json":
                benchmarks.extend(json.loads(path.read_text(encoding="utf-8"))["benchmarks"])
            if path.name == "coverage.xml":
                root = ElementTree.fromstring(path.read_bytes())
                parts = path.relative_to(source).parts
                language = next((part for part in parts if part in {"rust", "python", "typescript"}), "unknown")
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
    return {"coverage": coverage, "benchmarks": benchmarks, "errors": errors}, files


def stage(directory: Path, shared: Path, version: str) -> list[Path]:
    """Package Available Measurements and Raw Evidence in the Release Inventory."""
    summary, files = collect(directory)
    source = directory / "target/nightly-reports"
    index = shared / "benchmarks.json"
    benchmarks = sorted(summary["benchmarks"], key=identity)
    policy.write_json(index, {"schema": SCHEMA, "version": version, "benchmarks": benchmarks})
    policy.write_json(shared / "reports.json", summary)
    destination = shared / f"dokime-reports-{version}.zip"
    archive = zipfile.ZipFile(destination, "w", compression=zipfile.ZIP_DEFLATED)
    try:
        archive.write(index, "benchmarks.json")
        archive.write(shared / "reports.json", "summary.json")
        for path in files:
            archive.write(path, path.relative_to(source).as_posix())
    finally:
        archive.close()
    return [destination, index]


def regression(row: dict) -> float | None:
    """Percent Above the Baseline; None Without a Positive Baseline to Compare Against."""
    baseline = row["baseline"]
    if baseline is None or baseline <= 0:
        return None
    return (row["value"] - baseline) / baseline * 100


def table(summary: dict, results: dict, url: str, *, documentation: bool | None = None) -> str:
    """A Compact Report of Available Measurements, the Documentation Archive and Every Suite Outcome."""
    lines = ["| Result | Measurement |", "|---|---|"]
    if documentation is not None:
        lines.append(f"| Documentation Archive | {'Attached' if documentation else 'Missing; see the documentation build suite'} |")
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
