# Analyze the Evidence

[Automate a Test](automate.md) left you with `results/evidence.zip`. The report already shows the plots and verdicts. In this
tutorial you answer a question it doesn't: how long did each part take to reach 90 % of its target?

You need no host for this. Everything is in the ZIP. Plan about 15 minutes.

## Open the Archive

Samples come as [Polars](https://pola.rs) data frames, which need one more package:

```sh
uv add "dokime-sdk[polars]"
```

Then list the runs:

```python title="analyze.py"
from dokime_sdk import Evidence

evidence = Evidence.open("results/evidence.zip")
for run in evidence.executions:
    print(run.parameters["target"], run.outcome.status.name)
```

```sh
uv run python analyze.py
```

```text
60.0 PASSED
85.0 PASSED
105.0 FAILED
```

## See Why It Failed

Every criterion keeps the values it compared and their limits. Add this at the end:

```python title="analyze.py"
for run in evidence.executions:
    for criterion in run.criteria:
        for check in criterion.checks:
            print(criterion.label, check.label, round(check.value, 1), "of at most", check.max, check.unit)
```

The last line shows about 107 °C, of at most 95 °C.

## Load the Samples

Ask a run for the stream you declared, and you get one row per sample. The columns are your fields and the time:

```python title="analyze.py"
import polars as pl

from thermal.soak import Part

for run in evidence.executions:
    frame = run.samples(Part).to_polars()
    target = run.parameters["target"]
    start = frame["timestamp"][0]
    reached = frame.filter(pl.col("temperature") >= 0.9 * target)["timestamp"][0]
    print(target, "°C: 90 % after", round((reached - start).total_seconds(), 1), "s")
```

```text
60.0 °C: 90 % after 5.5 s
85.0 °C: 90 % after 2.9 s
105.0 °C: 90 % after 1.5 s
```

Your numbers differ a little. The surprise is that the hottest part was the fastest. Look at where each run starts: the script ran them one after the
other, so the chamber was still warm from the run before. No verdict would have told you that, but the samples do. In a real
test you would let the chamber cool down first.

:::note
You don't need the plugin's code to read an archive. `run.samples("thermal.part")` works with the name alone, and `run.streams`
lists the names.
:::

## Open It Without Python

The ZIP uses open formats, so other tools read it as well. `evidence.sqlite3` opens in any SQLite browser. The samples are Arrow
files, which Polars, pandas, DuckDB and MATLAB understand. [Evidence Archive](../reference/evidence-archive.md) describes every
table.

## Next

- [Compare Runs](../guides/app/compare-runs.md) in the app, without a script.
- [Python Client](../reference/python-client.md): what else a saved run offers.
