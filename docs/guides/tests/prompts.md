# Prompts

Some checks need eyes or hands. A prompt pauses the step until an operator answers, and the answer becomes evidence.

![A paused run asking the operator to inspect a charger](../../screenshots/prompt-light.png)

## Ask a Question

```python
from dokime_sdk.templates import TestTemplate, step


class Inspect(TestTemplate):
    @step("Inspect")
    async def inspect(self, ctx):
        self.answer = await ctx.prompt("Is the enclosure intact?", choices=["Yes", "No"])
```

Without `choices` the operator only confirms.

## Ask for Values

Declare a form with fields like [parameters](parameters.md). Units, limits and choices work the same way:

```python
from dokime_sdk.templates import Parameter, Prompt


class Inspection(Prompt):
    label = "Charger Inspection"
    supply: Parameter[float] = Parameter("Supply Voltage", unit="V", min=0)
    note: Parameter[str] = Parameter("Note", default="")
    passed: Parameter[bool] = Parameter("Passed", default=False)
```

Open it with values already filled in, and get the form back as submitted:

```python
    @step("Inspect Charger")
    async def inspect(self, ctx):
        inspection = await ctx.prompt(Inspection(note="Fan on"), description="Look at the indicator.")
        await ctx.note(f"Supply at {inspection.supply} V")
```

A field without a default starts empty and must be answered.

## When the Operator Cancels

Every prompt has a **Cancel** button. It raises `PromptCancelled`, which fails the step. Catch it to go on:

```python
from dokime_sdk.templates import PromptCancelled

try:
    answer = await ctx.prompt("Swap the cable now?", choices=["Done"])
except PromptCancelled:
    answer = "Skipped"
```

## Answer Without an Operator

In a script, `client.on_prompt` answers every question. In a test, `client.run` takes the answers by the prompt's text or
label:

```python
run = await client.run(ChargerTest, answers={"Look at the indicator.": Inspection(supply=12.1, passed=True)})
```

From a terminal:

```sh
dokime --remote lab.pair execution prompt answer <execution> --choice Yes
```
