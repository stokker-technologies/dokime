# Analyze the Evidence

You will open the `evidence.zip` saved in [Automate a Test](automate.md) and answer a question the report does not: how long
did each part take to reach 90 % of its target?

No host is needed. The archive holds everything.

## Open the Archive

Samples come back as [Polars](https://pola.rs) frames, which need one extra package:

```sh
uv add "dokime-sdk[polars]"
```

```python title="analyze.py"
from dokime_sdk import Evidence

evidence = Evidence.open("results/evidence.zip")
for run in evidence.executions:
    print(run.parameters["target"], run.outcome.status.name)
```

```text
60.0 PASSED
85.0 PASSED
105.0 FAILED
```

## See What Was Judged

```python title="analyze.py (continued)"
for run in evidence.executions:
    for criterion in run.criteria:
        for check in criterion.checks:
            print(criterion.label, check.label, round(check.value, 1), "of at most", check.max, check.unit)
```

## Load the Samples

`samples` takes the stream's class, or its name as text when you don't have the plugin's code:

```python title="analyze.py (continued)"
import polars as pl

from thermal.soak import Part

for run in evidence.executions:
    frame = run.samples(Part).to_polars()
    target = run.parameters["target"]
    start = frame["timestamp"][0]
    reached = frame.filter(pl.col("temperature") >= 0.9 * target)["timestamp"][0]
    print(target, "°C reached 90 % after", reached - start)
```

## Without Python

The ZIP is made of open formats. `evidence.sqlite3` opens in any SQLite browser, and the samples are Arrow files that
Polars, pandas, DuckDB and MATLAB read. [Evidence Archive](../reference/evidence-archive.md) describes every table and
folder.

## Next

- [Compare Runs](../guides/app/compare-runs.md) in the app, without a script.
- [Python Client](../reference/python-client.md) lists what a saved execution offers.
