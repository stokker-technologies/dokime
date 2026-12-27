# Dokime Python SDK

**Prove it works, in Python.**
Write hardware tests for [Dokime](https://github.com/stokker-technologies/dokime) and run them on any host, in async Python 3.13 or later.

[![PyPI](https://img.shields.io/pypi/v/dokime-sdk)](https://pypi.org/project/dokime-sdk/)

[Install](#install) · [Write a Test](#write-a-test) · [Guide](https://github.com/stokker-technologies/dokime/blob/dev/docs/guides/sdks/python.md) · [Docs](https://github.com/stokker-technologies/dokime/blob/dev/docs/index.md) · [Releases](https://github.com/stokker-technologies/dokime/releases)

## Install

```sh
uv add "dokime-sdk[polars]"
```

The `polars` extra reads samples as data frames. Leave it out where you only write tests.

Or start from a working project with the [`dokime` command](https://github.com/stokker-technologies/dokime#install):

```sh
dokime plugin new my-project --lang python
cd my-project
mise trust
dokime plugin dev .   # try it on a throwaway host
```

## Write a Test

One file declares a stream, a step and a limit, then runs the test on a host.

```python
import asyncio

from dokime_sdk import Plugin, Suite, connect
from dokime_sdk.templates import Check, Field, Observer, Stream, TestTemplate, criterion, step


class Temperature(Stream):
    part: Field[float] = Field("Part", unit="°C")


class Thermocouple(Observer):
    streams = (Temperature,)
    interval = 0.1

    async def sample(self, ctx):
        return Temperature(part=84.2)  # read your instrument here


class ThermalSoak(TestTemplate):
    observers = (Thermocouple,)

    @step("Soak")
    async def soak(self, ctx):
        await ctx.sleep(5)

    @criterion("Stays Below Limit")
    async def below_limit(self, ctx):
        part = await ctx.statistics(Temperature.part, step=self.soak)
        return Check("Highest Temperature", part.max, max=95.0, unit="°C")


class Climate(Suite):
    templates = [ThermalSoak]


class Bench(Plugin):
    version = "0.1.0"
    suites = [Climate]


async def main():
    client = await connect()  # DOKIME_REMOTE: a host address or .pair file
    await client.plugins.register(Bench())
    run = await client.run(ThermalSoak)
    print(run.outcome.status.name)
    await client.close()


asyncio.run(main())
```

Set `DOKIME_REMOTE` to a running host, such as `http://127.0.0.1:7000`, and run it. The run, its samples and the checked
limit are stored there, and the desktop app shows them live. Without a host, `dokime server --endpoint 127.0.0.1:7000
--storage ./data` starts one.

## Test It

`host()` starts an empty Dokime and deletes it afterwards, so a test runs in `pytest` or CI. It needs the `dokime` command on
`PATH`.

```python
from dokime_sdk import ResultStatus
from dokime_sdk.testing import host


async def test_thermal_soak():
    async with host() as client:
        await client.plugins.register(Bench())
        run = await client.run(ThermalSoak)
    assert run.outcome.status is ResultStatus.PASSED
```

## Learn More

| | |
| --- | --- |
| [Write Your First Test](https://github.com/stokker-technologies/dokime/blob/dev/docs/tutorials/first-test.md) | From an empty project to a finished report |
| [Tests](https://github.com/stokker-technologies/dokime/tree/dev/docs/guides/tests) | Streams, parameters, criteria, plots, prompts, files and logs |
| [Plugins](https://github.com/stokker-technologies/dokime/tree/dev/docs/guides/plugins) | Connect devices, serve operations, package and install |
| [Python guide](https://github.com/stokker-technologies/dokime/blob/dev/docs/guides/sdks/python.md) | Modules, async, logging and types |
| [Authoring](https://github.com/stokker-technologies/dokime/blob/dev/docs/reference/python-authoring.md) and [client](https://github.com/stokker-technologies/dokime/blob/dev/docs/reference/python-client.md) reference | Every name |

Examples: the [starter](https://github.com/stokker-technologies/dokime/tree/dev/sdk/python/examples/starter), a [thermal soak](https://github.com/stokker-technologies/dokime/blob/dev/sdk/python/examples/thermal_soak.py) with a
sweep, a plot and a question, a [larger plugin](https://github.com/stokker-technologies/dokime/tree/dev/sdk/python/examples/thermal) and a
[remote run](https://github.com/stokker-technologies/dokime/blob/dev/sdk/python/examples/remote/rehearse.py).

## Development

From a [checkout of this repository](https://github.com/stokker-technologies/dokime#build):

```sh
mise -C sdk/python run prepare
mise -C sdk/python run format
mise -C sdk/python run check
mise -C sdk/python run test -- --layer unit
mise -C sdk/python run example-test
```

The check task verifies formatting, lint, types, strict authored/generated stubs
and the three public modules. Generated wire modules remain private
and tracked. Regenerate through the generation tasks; never edit them by hand.
Repository host stories live in `tests/system/`; their shared host support lives
in `tests/support/`. They require prepared host fixtures and are not shipped in
the starter. Fixture lookup reads the exported build artifacts for `TEST_PROFILE`,
using `dev` when unset; `DOKIME_TEST_HOST` selects a prepared host explicitly.
Installed-wheel and cross-language stories remain repository proof.
