---
title: Python
description: Set up the Dokime SDK for Python, and what is particular to it.
---

The [`dokime-sdk`](https://pypi.org/project/dokime-sdk/) package writes test plugins and drives a running host. It needs
Python 3.13.

## Start a Project

```sh
dokime plugin new my-project --lang python
cd my-project
mise trust
dokime plugin dev .
```

This creates a working project and opens it in the app. To use the package in a project you already have:

```sh
uv add "dokime-sdk[polars]"
```

The `polars` extra reads samples as data frames. A project made with `dokime plugin new` already has it for its tests. Leave it out in
a plugin that doesn't need them.

## A Complete Test

Hold a load, sample the output and check that it stays in regulation, at three currents:

```python title="suites/power.py"
from dokime_sdk import Suite
from dokime_sdk.templates import (
    Check,
    Document,
    Field,
    Observer,
    Parameter,
    Parameters,
    Section,
    Stream,
    TestTemplate,
    TimeSeries,
    criterion,
    step,
)


class Rail(Stream):
    voltage: Field[float] = Field("Output Voltage", unit="V")


class RailObserver(Observer):
    streams = (Rail,)
    interval = 0.05

    async def sample(self, ctx):
        return Rail(voltage=12.0)


class LoadParameters(Parameters):
    load: Parameter[float] = Parameter("Load", unit="A", sweep=[10.0, 20.0, 40.0])


output = Section("Output", cards=[TimeSeries("Rail", y=[Rail.voltage])])


class LoadTest(TestTemplate):
    parameters: LoadParameters
    observers = (RailObserver,)
    execution_document = Document("Load Test", sections=[output])

    @step("Hold")
    async def hold(self, ctx):
        await ctx.note(f"Holding {self.parameters.load} A")
        await ctx.sleep(5)

    @criterion("Output in Regulation")
    async def regulated(self, ctx):
        voltage = await ctx.statistics(Rail.voltage)
        return Check("Lowest Voltage", voltage.min, min=11.88, unit="V")


class PowerSuite(Suite):
    templates = (LoadTest,)
```

List the suite in the plugin with `suites = (PowerSuite,)`.

## Good to Know

**Handlers are `async`.** While one waits, the others run. A driver call that blocks stops them all, sampling included. Run it in a
thread:

```python
reading = await asyncio.to_thread(instrument.read)
```

**Wait with `ctx.sleep`.** It follows the test's clock, so Pause and Stop work. `asyncio.sleep` doesn't know about either.

**Log as usual.** Lines from the standard `logging` module are stored with the run while a handler runs.

**Types help your editor.** The package is fully typed, so a misspelled field is an error before you run anything. To get completion in
handlers, annotate `ctx` with `Context` from `dokime_sdk.templates` in steps and criteria, and from `dokime_sdk.operations` in
observers and operations.

**The version comes from the package.** A plugin that isn't an installed package, such as a single file, states `version = "1.0.0"` on
its class.

## Read On

- [Write Tests](../tests/parameters.md): one guide per task. Choose your language once, and every example follows.
- [Set Up a Plugin Project](../plugins/project.md): what the files are for.
- Reference: [Python Authoring](../../reference/python-authoring.md) and [Python Client](../../reference/python-client.md).
- Examples: the [starter](../../../sdk/python/examples/starter), a [thermal test](../../../sdk/python/examples/thermal) and a
  [script that runs it on a remote host](../../../sdk/python/examples/remote/rehearse.py).
