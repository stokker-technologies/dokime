# Criteria

A criterion decides whether one thing about the run is good enough. The test passes when all of them do.

## Compare With a Limit

Return a `Check`. Dokime compares the value with its limits, and shows both in the app and the report.

```python
from dokime_sdk.templates import Check, TestTemplate, criterion


class LoadTest(TestTemplate):
    observers = (RailObserver,)

    @criterion("Output in Regulation")
    async def regulated(self, ctx):
        voltage = await ctx.statistics(Rail.voltage)
        return [
            Check("Lowest Voltage", voltage.min, min=11.88, unit="V"),
            Check("Highest Voltage", voltage.max, max=12.12, unit="V"),
        ]
```

- `min` and `max` are inclusive. `equals` compares a text, a number or a boolean.
- A criterion with several checks passes when each one does.
- A value that is not a number fails.

A test without criteria never passes: its result stays **Pending**. A list without checks, or a check without a limit, is an error rather than a pass.

## Answer Yes or No

Return `True` or `False` when there is no number to show:

```python
    @criterion("Enclosure Intact")
    async def intact(self, ctx):
        return self.answer == "Yes"
```

Prefer `Check` where you can. "55.8 mV, at most 50 mV" says more than "Failed".

## What the Results Mean

| Criterion | |
| --- | --- |
| **Passed**, **Failed** | It was judged |
| **Errored** | It raised an exception, so nobody knows. The run does not pass |
| **Not Evaluated** | The run ended first, for example because someone stopped it |

## Fail Early

A step that raises an exception ends the run, and the remaining steps are skipped. Use that for a condition that makes the
rest pointless or unsafe:

```python
    @step("Check Interlock")
    async def interlock(self, ctx):
        if not bench.door_closed():
            raise RuntimeError("Close the Chamber Door, Then Re-Run")
```

Whatever happens, `cleanup` runs last. Turn off supplies there, not in the final step:

```python
    async def cleanup(self, ctx):
        bench.output_off()
```

There, `ctx.termination` says how the run ended, such as `Termination.STOPPED` from `dokime_sdk.templates`.
