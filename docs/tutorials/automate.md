# Automate a Test

You wrote a test in [Write Your First Test](first-test.md) and clicked **Start** in the app. Now you run the same test from a
script, then let a build server run it on every change. You need the `thermal` project from that tutorial. Plan about 20
minutes.

## Start a Host

The app contains a **host**, the program that runs tests and stores their results. A script needs one too, so start one in a
terminal of its own and leave it running:

```sh
dokime server --endpoint 127.0.0.1:7000 --storage ./data
```

## Run the Test From a Script

Save this next to `pyproject.toml`:

```python title="run.py"
import asyncio

from dokime_sdk import connect

from thermal.plugin import ExamplePlugin
from thermal.soak import SoakParameters, ThermalSoak


async def main():
    client = await connect("http://127.0.0.1:7000")
    await client.plugins.register(ExamplePlugin())

    run = await client.run(
        ThermalSoak,
        SoakParameters(target=60.0),
        answers={"Is the enclosure intact?": "Yes"},
    )
    print(run.outcome.status.name)

    await client.close()


asyncio.run(main())
```

The script does what you did by hand. It offers your plugin to the host, runs one case and answers the question. Run it in a
second terminal:

```sh
uv run python run.py
```

After about 20 seconds it prints `PASSED`.

## Run All Cases and Save the Report

A single result is useful in a script. For a colleague you want all three temperatures in one cycle, with a report. Replace
`main`:

```python title="run.py"
from dokime_sdk import PromptAnswer


async def inspect(question):
    print(question.text)
    return PromptAnswer("Yes")


async def main():
    client = await connect("http://127.0.0.1:7000")
    client.on_prompt(inspect)
    await client.plugins.register(ExamplePlugin())

    cycle = await client.cycle(label="Enclosure Rev C")
    for case in await client.cases.create(ThermalSoak):
        execution = await cycle.execution(case)
        async for progress in execution.run():
            print(case.label, progress.phase)
        outcome = await execution.seal()
        print(case.label, outcome.status.name)

    await cycle.seal()
    report, evidence = await cycle.save("results")
    print("Saved", report, "and", evidence)
    await client.close()
```

`client.cases.create` without parameters makes the three cases you declared with `sweep`. The loop runs them one after the
other, which the chamber needs. A function answers the questions this time, so you could also ask somebody.

Run it again. After a minute you have `results/report.html` and `results/evidence.zip`. The third case fails, as it should.

:::tip
You can watch a script at work. In the app, open **Settings > Connection** and connect to `http://127.0.0.1:7000`.
:::

## Check the Test Itself

What if somebody changes the limit by accident? A normal Python test can catch that. It starts an empty host for a moment, so
you don't need the one in the other terminal:

```python title="tests/test_soak.py"
import unittest

from dokime_sdk import ResultStatus
from dokime_sdk.testing import host

from thermal.plugin import ExamplePlugin
from thermal.soak import SoakParameters, ThermalSoak

ANSWERS = {"Is the enclosure intact?": "Yes"}


class SoakTests(unittest.IsolatedAsyncioTestCase):
    async def test_the_limit_decides(self) -> None:
        async with host() as client:
            await client.plugins.register(ExamplePlugin())
            cool = await client.run(ThermalSoak, SoakParameters(target=60.0), answers=ANSWERS)
            hot = await client.run(ThermalSoak, SoakParameters(target=105.0), answers=ANSWERS)
        self.assertEqual(cool.outcome.status, ResultStatus.PASSED)
        self.assertEqual(hot.outcome.status, ResultStatus.FAILED)
```

```sh
uv run python -m unittest
```

The second case has to fail for this test to pass. That proves your limit really catches a hot part.

## Let CI Run It

If your project is on GitHub, this file runs the tests on every push:

```yaml title=".github/workflows/test.yml"
on: [push]

jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - uses: jdx/mise-action@v4
      - run: uv sync
      - run: uv run python -m unittest
```

`mise.toml` in your project already names the `dokime` command, so the second step installs it.

## Next

- [Analyze the Evidence](analyze-evidence.md) you just saved.
- [Run Tests From a Script](../guides/automation/scripts.md): the same in Rust, C# and C++, and more ways to do it.
- [Reach a Bench From Another PC](../guides/hosts/remote-access.md): run the script against a bench from your desk.
