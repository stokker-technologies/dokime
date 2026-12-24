<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/organization/logos/transparent-on-dark.svg">
    <img src="assets/organization/logos/transparent-on-light.svg" width="140" alt="">
  </picture>
  <br>
  Dokime
</h1>

<p align="center">
  <b>Prove it works.</b><br>
  Write a hardware test in Python. Watch it live. Hand over one HTML file with the evidence.
</p>

<p align="center">
  <a href="https://github.com/stokker-technologies/dokime/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/stokker-technologies/dokime"></a>
  <a href="https://github.com/stokker-technologies/dokime/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/stokker-technologies/dokime/ci.yml?branch=dev&label=CI"></a>
  <a href="https://pypi.org/project/dokime-sdk/"><img alt="PyPI" src="https://img.shields.io/pypi/v/dokime-sdk"></a>
  <a href="https://crates.io/crates/dokime"><img alt="crates.io" src="https://img.shields.io/crates/v/dokime"></a>
  <a href="LICENSE"><img alt="Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-blue"></a>
</p>

<p align="center">
  <a href="https://github.com/stokker-technologies/dokime/releases/latest"><b>Download</b></a> ·
  <a href="#test">Test</a> ·
  <a href="#automate">Automate</a> ·
  <a href="#assistants">MCP</a> ·
  <a href="#any-language">SDKs</a> ·
  <a href="#install">Install</a> ·
  <a href="https://stokkertechnologies.ch/en/open-source/dokime">Website</a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/screenshots/hero-dark.png">
  <img src="assets/screenshots/hero-light.png" alt="A cycle of three thermal soaks running live: two passed, the third crossing its temperature limit">
</picture>

## Test

Streams, steps, prompts, limits. This file is the test in the picture above.

```python
from dokime_sdk import Plugin, Suite
from dokime_sdk.templates import Check, Document, Field, Observer, Parameter, Parameters, ReferenceLine
from dokime_sdk.templates import Section, Stream, TestTemplate, TimeSeries, criterion, step

from chamber import chamber  # your instrument driver

LIMIT = 95.0


class Temperature(Stream):
    part: Field[float] = Field("Part", unit="°C")


class Thermocouple(Observer):
    streams = (Temperature,)
    interval = 0.1

    async def sample(self, ctx):
        return Temperature(part=chamber.read())


class Soak(Parameters):
    target: Parameter[float] = Parameter("Target", unit="°C", sweep=[60.0, 85.0, 105.0])


limit = ReferenceLine(LIMIT, label="Limit")
plot = TimeSeries("Part Temperature", y=[Temperature.part], reference_lines=[limit])
report = Document("Thermal Soak", sections=[Section("Chamber", cards=[plot])])


class ThermalSoak(TestTemplate):
    parameters: Soak
    observers = (Thermocouple,)
    execution_document = cycle_document = report

    @step("Soak")
    async def soak(self, ctx):
        chamber.target = self.parameters.target
        await ctx.sleep(25)

    @step("Inspect")
    async def inspect(self, ctx):
        self.answer = await ctx.prompt("Is the enclosure intact?", choices=["Yes", "No"])

    @criterion("Stays Below Limit")
    async def below_limit(self, ctx):
        part = await ctx.statistics(Temperature.part, step=self.soak)
        return Check("Highest Temperature", part.max, max=LIMIT, unit="°C")

    @criterion("Enclosure Intact")
    async def intact(self, ctx):
        return self.answer == "Yes"

    async def cleanup(self, ctx):
        await chamber.cool()


class Climate(Suite):
    templates = [ThermalSoak]


class Bench(Plugin):
    version = "1.0.0"
    suites = [Climate]
```

`sweep` turned one template into three cases.

## Plot

Eleven plot kinds, live during the run and unchanged in the report.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/screenshots/plots-dark.png">
  <img src="assets/screenshots/plots-light.png" alt="Four plots from one run: a charge curve on two axes, a cell temperature heat strip, a motor efficiency map and a vibration spectrum">
</picture>

```python
HeatStrip(
    "Cell Temperature",
    y=[Cells.temperature],
    cells=Cells.cell,
    facet=Cells.module,
)
```

## Ask

Some checks need eyes. The run waits, and the answer becomes evidence.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/screenshots/prompt-dark.png">
  <img src="assets/screenshots/prompt-light.png" alt="A paused run asking the operator to inspect a charger, with a note field and Yes and No buttons">
</picture>

## Report

One HTML file. Plots stay interactive. No server, no viewer, no account.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/screenshots/report-dark.png">
  <img src="assets/screenshots/report-light.png" alt="The HTML report of the finished cycle: every case, operator answer and plot, with the overall result Failed">
</picture>

## Automate

Run the same test from a script or CI. The desktop app follows along.

```python
import asyncio

from dokime_sdk import connect

from thermal import Bench, ThermalSoak


async def main():
    client = await connect()  # DOKIME_REMOTE: a host address or .pair file
    await client.plugins.register(Bench())
    cycle = await client.cycle(label="Enclosure Rev C")
    cases = await client.cases.create(ThermalSoak)
    for execution in [await cycle.execution(case) for case in cases]:
        async for progress in execution.run():
            print(progress.phase)
        await execution.seal()
    await cycle.seal()
    await cycle.save("results")  # report.html and evidence.zip
    await client.close()


asyncio.run(main())
```

Then read the evidence offline, as [Polars](https://pola.rs) frames:

```python
from dokime_sdk import Evidence

from thermal import Temperature

evidence = Evidence.open("results/evidence.zip")
for execution in evidence.executions:
    print(execution.samples(Temperature).to_polars())
```

Inside the ZIP: SQLite, Arrow and your files. Nothing proprietary.

## Assistants

Your AI assistant can run the bench too. The desktop app is an [MCP](https://modelcontextprotocol.io) server:

```json
{
  "mcpServers": {
    "dokime": {
      "type": "http",
      "url": "http://127.0.0.1:7338/mcp",
      "headers": { "Authorization": "Bearer <key>" }
    }
  }
}
```

**Settings > Assistants > Copy Setup** fills in the key. Then ask:

> Run Thermal Soak at 60, 85 and 105 °C. Which one crossed the limit, and when?

It plans cases, starts runs, answers prompts and reads samples on whichever host the app is connected to. Public plugin operations become tools as well. Secrets, installs, settings and deletions stay with you.

## Any Language

Python is one of four. Every SDK writes tests and drives hosts.

| | | |
| --- | --- | --- |
| [**Python**](sdk/python/README.md) 3.13+ | `uv add "dokime-sdk[polars]"` | [PyPI](https://pypi.org/project/dokime-sdk/) |
| [**Rust**](sdk/rust/README.md) | `cargo add dokime` | [crates.io](https://crates.io/crates/dokime) |
| [**C#**](sdk/csharp/README.md) .NET 10 | `dotnet add package Dokime` | [NuGet](https://www.nuget.org/packages/Dokime) |
| [**C++**](sdk/cpp/README.md) 20 | `dokime plugin new my-project --lang cpp` | [Releases](https://github.com/stokker-technologies/dokime/releases) |

## Plugins

Package a test once, install it on any bench.

```sh
dokime plugin new my-project     # a working starter
cd my-project && mise trust
dokime plugin dev .              # try it on a throwaway host
dokime plugin bundle . --out ../my-project.dokime
```

## Remote

Leave the host at the bench, open it at its network address and hand out an access file:

```sh
dokime server --endpoint 127.0.0.1:7000 --storage ./data
dokime --endpoint http://127.0.0.1:7000 access listen 192.168.1.20:7443
dokime --endpoint http://127.0.0.1:7000 access pairing export --label Lab --out lab.pair
```

Then work from anywhere on the network:

```sh
dokime --remote lab.pair execution list
dokime --remote lab.pair execution start <execution>
```

The connection is encrypted and pinned to that host. Python takes the same file: `connect("lab.pair")`. The desktop shares its own host under **Settings > Sharing**.

## And

- **Files and logs** followed over FTP or from disk, with patterns that turn log lines into records.
- **Traceability** of versions and operator, stored with every run.
- **Sealed evidence**: a finished run is read-only.
- **Microsoft Fabric** sync, as a bundled plugin.
- **Command palette**, touch layout, light and dark.

## Install

**Desktop**, from the [latest release](https://github.com/stokker-technologies/dokime/releases/latest):

| | |
| --- | --- |
| **Windows** x64 | `-setup.exe`, no administrator rights needed |
| **Debian, Ubuntu** x64 | `.deb` |
| **Fedora, RHEL** x64 | `.rpm` |

It includes the `dokime` command. For the command alone, use [mise](https://mise.jdx.dev):

```sh
mise use -g "github:stokker-technologies/dokime[matching=dokime-cli]"
```

`dokime completions` prints completions for your shell.

Dokime is pre-1.0: a release can change APIs and the storage format. Export what you need before you upgrade.

## Build

```sh
git clone https://github.com/stokker-technologies/dokime.git && cd dokime
mise trust && mise install
mise run build
```

`mise tasks` lists the rest. [Contributing](CONTRIBUTING.md) · [Security](.github/SECURITY.md) · [Notice](NOTICE)

<sub>From Greek δοκιμή, a test that proves. Built by [Stokker Technologies](https://stokkertechnologies.ch), [Apache-2.0](LICENSE).</sub>
