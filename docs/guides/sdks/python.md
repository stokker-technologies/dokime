---
title: Python
description: Write tests and drive hosts from Python.
---

The [`dokime-sdk`](https://pypi.org/project/dokime-sdk/) package writes test plugins and drives a running host. It needs
Python 3.13. The guides on this site use Python throughout, so this page covers what is particular to it.

## Start a Project

```sh
dokime plugin new my-project --lang python
cd my-project
mise trust
dokime plugin dev .
```

Or add it to an existing project:

```sh
uv add "dokime-sdk[polars]"
```

The `polars` extra reads samples as data frames. Leave it out in a plugin that does not need them.

## Modules

| Import from | |
| --- | --- |
| `dokime_sdk` | `Plugin`, `Suite`, `connect`, `Evidence`, results and prompt answers |
| `dokime_sdk.templates` | What a test is made of: streams, steps, criteria, plots, documents |
| `dokime_sdk.operations` | Operations, settings, secrets, resources and errors |
| `dokime_sdk.testing` | `host`, an empty host for a test |

[Python Authoring](../../reference/python-authoring.md) and [Python Client](../../reference/python-client.md) list the names in
each.

## Async

Handlers are `async`. While one waits, the others run, so a blocking call stops sampling and every other step of the
plugin. Run it in a thread:

```python
reading = await asyncio.to_thread(instrument.read)
```

Wait with `ctx.sleep`, not `asyncio.sleep`. It follows the test's clock, so Pause and Stop work.

## Logging

Use the standard library. While a handler runs, its log lines are stored with the execution:

```python
import logging

log = logging.getLogger(__name__)


class Soak(TestTemplate):
    @step("Soak")
    async def soak(self, ctx):
        log.info("Heater on")
```

## Types

The package is fully typed. `Rail.voltage` is a field expression and `row.voltage` a `float`, so a misspelled field is an
error in your editor. Annotate contexts to get completion in handlers:

```python
from dokime_sdk import operations
from dokime_sdk.templates import Context


class RailObserver(Observer):
    streams = (Rail,)

    async def sample(self, ctx: operations.Context) -> Rail:
        return Rail(voltage=12.0, current=1.0)


class Hold(TestTemplate):
    observers = (RailObserver,)

    @step("Hold")
    async def hold(self, ctx: Context) -> None:
        await ctx.sleep(5)
```

Steps and criteria get the context of `dokime_sdk.templates`, observers and operations the one of `dokime_sdk.operations`.

## Test Your Tests

`host()` starts an empty Dokime for one test and deletes it afterwards. `client.run` runs one case and returns its saved
result:

```python
from dokime_sdk import ResultStatus
from dokime_sdk.testing import host


async def test_hold():
    async with host() as client:
        await client.plugins.register(ExamplePlugin())
        run = await client.run(Hold)
    assert run.outcome.status is ResultStatus.PASSED
```

It needs the `dokime` command on `PATH`. `client.run_all` runs every case of a sweep and returns a list.

## Version

A plugin takes its version from the installed package. A plugin without one, such as a single file, states
`version = "1.0.0"` on its class.

## Examples

- [Starter](../../../sdk/python/examples/starter): the project `dokime plugin new` creates.
- [Thermal](../../../sdk/python/examples/thermal): parameters, records, observers and window sampling.
- [Rehearse](../../../sdk/python/examples/remote/rehearse.py): run one test on a remote host and save its report.
