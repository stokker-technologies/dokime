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
  <a href="LICENSE"><img alt="Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-blue"></a>
</p>

<p align="center">
  <a href="https://github.com/stokker-technologies/dokime/releases/latest"><b>Download</b></a> ·
  <a href="docs/getting-started/quickstart.md">Quickstart</a> ·
  <a href="#any-language">SDKs</a> ·
  <a href="#assistants">MCP</a> ·
  <a href="docs/index.md">Docs</a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/hero-dark.png">
  <img src="docs/screenshots/hero-light.png" alt="A cycle of three thermal soaks running live: two passed, the third crossing its temperature limit">
</picture>

> [!WARNING]
> **Dokime is an alpha.** The app and the API are in daily use, but still unstable: bugs get fixed as they turn up,
> and a release can change the API or the storage format. [Report a bug](https://github.com/stokker-technologies/dokime/issues).

## Test

A stream, a step and a limit.

```python
from dokime_sdk import Plugin, Suite
from dokime_sdk.templates import Check, Field, Observer, Stream, TestTemplate, criterion, step

from chamber import chamber  # your instrument driver


class Temperature(Stream):
    part: Field[float] = Field("Part", unit="°C")


class Thermocouple(Observer):
    streams = (Temperature,)
    interval = 0.1

    async def sample(self, ctx):
        return Temperature(part=chamber.read())


class ThermalSoak(TestTemplate):
    observers = (Thermocouple,)

    @step("Soak")
    async def soak(self, ctx):
        chamber.heat(85.0)
        await ctx.sleep(25)

    @criterion("Stays Below Limit")
    async def below_limit(self, ctx):
        part = await ctx.statistics(Temperature.part, step=self.soak)
        return Check("Highest Temperature", part.max, max=95.0, unit="°C")


class Climate(Suite):
    templates = [ThermalSoak]


class Bench(Plugin):
    version = "1.0.0"
    suites = [Climate]
```

The [whole test in the picture](sdk/python/examples/thermal_soak.py) brings a simulated chamber, so you can run it.
[Write your first test →](docs/tutorials/first-test.md)

## Sweep

Three temperatures, three cases.

```python
class Soak(Parameters):
    target: Parameter[float] = Parameter("Target", unit="°C", sweep=[60.0, 85.0, 105.0])
```

Or type the values in the app. [Parameters →](docs/guides/tests/parameters.md)

<table>
<tr>
<td width="50%">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/configure-dark.png">
  <img src="docs/screenshots/configure-light.png" alt="A test's parameters, with 10, 20 and 40 A typed as its load current">
</picture>
</td>
<td width="50%">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/sweep-dark.png">
  <img src="docs/screenshots/sweep-light.png" alt="The three cases those values make, ready to join a cycle">
</picture>
</td>
</tr>
</table>

## Plot

Eleven kinds, live during the run and unchanged in the report. [Plots →](docs/guides/tests/plots.md)

```python
limit = ReferenceLine(95.0, label="Limit")
plot = TimeSeries("Part Temperature", y=[Temperature.part], reference_lines=[limit])
report = Document("Thermal Soak", sections=[Section("Chamber", cards=[plot])])
```

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/plots-dark.png">
  <img src="docs/screenshots/plots-light.png" alt="Four plots from one run: a charge curve on two axes, a cell temperature heat strip, a motor efficiency map and a vibration spectrum">
</picture>

## Ask

Some checks need eyes. The run waits, and the answer becomes evidence. [Prompts →](docs/guides/tests/prompts.md)

```python
answer = await ctx.prompt("Is the enclosure intact?", choices=["Yes", "No"])
```

Or ask for a whole form:

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/prompt-dark.png">
  <img src="docs/screenshots/prompt-light.png" alt="A paused run asking the operator to inspect a charger, with a note field and Yes and No buttons">
</picture>

## Report

One HTML file. Plots stay interactive. No server, no viewer, no account. [Reports and evidence →](docs/guides/app/reports-and-evidence.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/report-dark.png">
  <img src="docs/screenshots/report-light.png" alt="The HTML report of the finished cycle: every case, operator answer and plot, with the overall result Failed">
</picture>

## Compare

Tick two runs or more. What differs stands out. [Compare runs →](docs/guides/app/compare-runs.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/comparison-dark.png">
  <img src="docs/screenshots/comparison-light.png" alt="Three runs side by side, with their currents and results highlighted">
</picture>

## Automate

Run the same test from a script or CI. The desktop app follows along. [Automate a test →](docs/tutorials/automate.md)

```python
import asyncio

from dokime_sdk import connect

from thermal import Bench, ThermalSoak


async def main():
    client = await connect()  # DOKIME_REMOTE: a host address or .pair file
    await client.plugins.register(Bench())
    cycle = await client.cycle(label="Enclosure Rev C")
    cases = await client.cases.create(ThermalSoak)  # one per swept value
    for execution in [await cycle.execution(case) for case in cases]:
        async for progress in execution.run():
            print(progress.phase)
        await execution.seal()
    await cycle.seal()
    await cycle.save("results")  # report.html and evidence.zip
    await client.close()


asyncio.run(main())
```

## Analyze

Read the evidence offline, as [Polars](https://pola.rs) frames.

```python
from dokime_sdk import Evidence

from thermal import Temperature

evidence = Evidence.open("results/evidence.zip")
for execution in evidence.executions:
    print(execution.samples(Temperature).to_polars())
```

Inside the ZIP: SQLite, Arrow and your files. Nothing proprietary. [Evidence archive →](docs/reference/evidence-archive.md)

## Assistants

The desktop app is an [MCP](https://modelcontextprotocol.io) server, so Claude Code, Cursor or any other client can run the bench.

> Run Thermal Soak at 60, 85 and 105 °C. Which one crossed the limit, and when?

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/assistants-dark.png">
  <img src="docs/screenshots/assistants-light.png" alt="The Assistants page in Settings, with assistant access switched on and a Copy Setup button">
</picture>

**Copy Setup** gives your assistant the address and its key. Secrets, installs, settings and deletions stay with you.
[Assistants →](docs/guides/app/assistants.md)

## Any Language

Every SDK writes tests and drives hosts.

| | | |
| --- | --- | --- |
| [**Python**](sdk/python/README.md) 3.13+ | `uv add "dokime-sdk[polars]"` | [PyPI](https://pypi.org/project/dokime-sdk/) |
| [**Rust**](sdk/rust/README.md) | `cargo add dokime` | [crates.io](https://crates.io/crates/dokime) |
| [**C#**](sdk/csharp/README.md) .NET 10 | `dotnet add package Dokime` | [NuGet](https://www.nuget.org/packages/Dokime) |
| [**C++**](sdk/cpp/README.md) 20 | `dokime plugin new my-project --lang cpp` | [Releases](https://github.com/stokker-technologies/dokime/releases) |

## Plugins

Package a test once, install it on any bench. [Package and install →](docs/guides/plugins/package.md)

```sh
dokime plugin new my-project     # a working starter
cd my-project && mise trust
dokime plugin dev .              # try it on a throwaway host
dokime plugin bundle . --out ../my-project.dokime
```

## Remote

Leave the host at the bench. Hand out one access file.

```sh
dokime server --endpoint 127.0.0.1:7000 --storage ./data
dokime --endpoint http://127.0.0.1:7000 access listen 192.168.1.20:7443
dokime --endpoint http://127.0.0.1:7000 access pairing export --label Lab --out lab.pair
```

Then work from anywhere on the network, encrypted and pinned to that host:

```sh
dokime --remote lab.pair execution list
```

The app and every SDK open the same file. [Remote access →](docs/guides/hosts/remote-access.md)

## And

- **Files and logs** followed over FTP or from disk, with patterns that turn log lines into records. [→](docs/guides/tests/files-and-logs.md)
- **Traceability** of versions and operator, stored with every run. [→](docs/guides/plugins/connect-devices.md#say-which-device-you-tested)
- **Sealed evidence**: a finished run is read-only. [→](docs/explanation/evidence.md)
- **Microsoft Fabric** sync, as a bundled plugin. [→](docs/guides/hosts/fabric.md)
- **Command palette**, editable shortcuts, touch layout, light and dark. [→](docs/reference/shortcuts.md)

## Install

**Desktop**, from the [latest release](https://github.com/stokker-technologies/dokime/releases/latest):

| | |
| --- | --- |
| **Windows** x64 | `-setup.exe`, no administrator rights needed |
| **Debian, Ubuntu** x64 | `.deb` |
| **Fedora, RHEL** x64 | `.rpm` |

Every release after v0.1.28 is signed. To check a download on Linux, save `SHA256SUMS` and `SHA256SUMS.minisig` from the
same release beside it and run [minisign](https://jedisct1.github.io/minisign/):

```sh
minisign -Vm SHA256SUMS -P RWRe8Q6mgoOQfRrmgCHjIKyCuz7rWG8PdnPiffl/XED88VzbGDWEo1f0 \
  && sha256sum --check --ignore-missing SHA256SUMS
```

The desktop app includes the `dokime` command. For the command alone, use [mise](https://mise.jdx.dev):

```sh
mise use -g "github:stokker-technologies/dokime[matching=dokime-cli]"
```

Dokime is pre-1.0: a release can change APIs and the storage format. [Back up before you upgrade →](docs/guides/hosts/backup-and-upgrade.md)

## Build

```sh
git clone https://github.com/stokker-technologies/dokime.git && cd dokime
mise trust && mise install
mise run prepare
mise run build
```

`mise tasks` lists the rest. [Contributing](CONTRIBUTING.md) · [Architecture](docs/explanation/architecture.md) · [Security](.github/SECURITY.md) · [Notice](NOTICE)

<sub>From Greek δοκιμή, a test that proves. Built by [Stokker Technologies](https://stokkertechnologies.ch), [Apache-2.0](LICENSE).</sub>
