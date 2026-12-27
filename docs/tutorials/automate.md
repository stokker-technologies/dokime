# Automate a Test

You will run the thermal soak of [Write Your First Test](first-test.md) from a script, then turn it into an automated test
for CI. Work in the same `thermal` project.

## Run It From a Script

A script is a client like the desktop app. It registers the plugin with a host, creates the cases and runs them.

```python title="run.py"
import asyncio

from dokime_sdk import PromptAnswer, connect

from thermal.plugin import ExamplePlugin
from thermal.soak import ThermalSoak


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


asyncio.run(main())
```

Start a host in one terminal:

```sh
dokime server --endpoint 127.0.0.1:7000 --storage ./data
```

Run the script in another:

```sh
uv run python run.py
```

It prints each phase as it happens, then saves `results/report.html` and `results/evidence.zip`. The third case fails, as
it should.

:::tip
The desktop app can watch while the script runs. Connect it to the same host under **Settings > Connection**.
:::

## Choose the Cases

`client.cases.create(ThermalSoak)` uses the sweep you declared. Pass parameters to choose for yourself; each value is one
case:

```python
from thermal.soak import SoakParameters

cases = await client.cases.create(ThermalSoak, [SoakParameters(target=70.0), SoakParameters(target=90.0)])
```

## Make It a CI Test

`dokime_sdk.testing.host` starts an empty host for the length of a test and deletes it afterwards. `client.run` does
everything the script did for one case and returns the saved result.

```python title="tests/test_soak.py"
import unittest

from dokime_sdk import ResultStatus
from dokime_sdk.testing import host

from thermal.plugin import ExamplePlugin
from thermal.soak import SoakParameters, ThermalSoak

ANSWERS = {"Is the enclosure intact?": "Yes"}


class Soak(unittest.IsolatedAsyncioTestCase):
    async def test_limit_decides_the_result(self) -> None:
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

The test needs the `dokime` command on `PATH`. The project's `mise.toml` already lists it, so in CI this is enough:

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

## Next

- [Analyze the Evidence](analyze-evidence.md) you just saved.
- [Remote Access](../guides/hosts/remote-access.md): run the script against the bench from your desk.
- [Python Client](../reference/python-client.md) lists every call.
