# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"Turn Desktop Stage and Resource Observations Into Shared Benchmark Rows."

# === Imports === #

# Standard Library Imports
import json
import math
from pathlib import Path
from statistics import median

# Third Party Imports
# Local Imports

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# Sample Fields Published Beside the Named Stages, With Their Units.
FIELDS = (
    ("firstVisibleMs", "first_visible", "ms"),
    ("allVisibleMs", "all_visible", "ms"),
    ("durationMs", "duration", "ms"),
    ("resourceWindowMs", "resource_window", "ms"),
    ("cpuSeconds", "cpu", "s"),
    ("peakMemoryBytes", "memory_peak", "bytes"),
    ("bytes", "received", "bytes"),
    ("queueDepth", "queue_depth", "frames"),
    ("frameMisses", "frame_misses", "frames"),
)

# === Types === #

# === Classes === #

# === Public Functions === #


def rows(source: Path) -> list[dict]:
    """One p50 and p95 Row per Stage of Each History Size, Plot Count and Condition, Plus Its Refusal Count."""
    current = json.loads(source.read_text(encoding="utf-8"))
    groups: dict[tuple[int, int, str], list[dict]] = {}
    for result in current["results"]:
        key = (result.get("rows", current["fixture"]["rows"]), result["count"], result["condition"])
        groups.setdefault(key, []).append(result)
    published = []
    for (history_rows, count, condition), samples in sorted(groups.items()):
        case = f"{history_rows}/{count}/{condition}"
        metrics: dict[tuple[str, str], list[float]] = {}
        for sample in samples:
            for stage, values in [*sample["backendStages"].items(), *sample["stages"].items()]:
                metrics.setdefault((stage, "ms"), []).append(sum(values))
            if sample["queryMs"]:
                metrics.setdefault(("backend_query", "ms"), []).append(sum(sample["queryMs"]))
            for field, metric, unit in FIELDS:
                if sample.get(field) is not None:
                    metrics.setdefault((metric, unit), []).append(sample[field])
        for (metric, unit), values in sorted(metrics.items()):
            ordered = sorted(values)
            if not all(math.isfinite(value) for value in ordered):
                raise ValueError(f"Collect Desktop Bench: invalid samples: {case}/{metric}")
            for quantile, value in (("p50", median(ordered)), ("p95", ordered[max(0, math.ceil(len(ordered) * 0.95) - 1)])):
                published.append(
                    {
                        "case": case,
                        "metric": f"{metric}.{quantile}",
                        "unit": unit,
                        "value": value,
                        "low": ordered[0],
                        "high": ordered[-1],
                        "samples": len(ordered),
                    }
                )
        refused = sum(sample["outcome"] == "refused" for sample in samples)
        published.append({"case": case, "metric": "refusals", "unit": "cases", "value": refused, "samples": len(samples)})
    return published


# === Private Functions === #

# === Entry Point === #
