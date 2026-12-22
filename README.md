# Dokime

[![Release](https://img.shields.io/github/v/release/stokker-technologies/dokime)](https://github.com/stokker-technologies/dokime/releases)
[![CI](https://img.shields.io/github/actions/workflow/status/stokker-technologies/dokime/ci.yml?branch=dev&label=CI)](https://github.com/stokker-technologies/dokime/actions/workflows/ci.yml)
[![Nightly](https://img.shields.io/github/actions/workflow/status/stokker-technologies/dokime/nightly.yml?branch=dev&label=Nightly)](https://github.com/stokker-technologies/dokime/actions/workflows/nightly.yml)
[![crates.io](https://img.shields.io/crates/v/dokime)](https://crates.io/crates/dokime)
[![PyPI](https://img.shields.io/pypi/v/dokime-sdk)](https://pypi.org/project/dokime-sdk/)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)

<!-- OpenSSF Scorecard badge: pending verified URL from the supply-chain owner. -->
<!-- OpenSSF Best Practices badge: pending enrolled project ID and verified status from the supply-chain owner. -->

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/organization/logos/transparent-on-dark.svg">
    <img src="assets/organization/logos/transparent-on-light.svg" alt="Dokime logo" height="256">
  </picture>
</p>

[Website](https://stokkertechnologies.ch/en/open-source/dokime) · [Install](#install) · [Quick Start](#quick-start) · [SDKs](#sdks) · [Releases](https://github.com/stokker-technologies/dokime/releases)

**Run repeatable engineering tests. Keep the evidence.**

Dokime runs test procedures defined by plugins, captures typed measurements and
records, and keeps the evidence behind every result. The host owns sequencing,
operator questions, retries, cancellation, cleanup and reports, so a plugin only
describes the procedure and talks to the hardware.

## Features

- **Suites and templates**: Parameters, ordered steps, observers and pass/fail criteria.
- **Plugins in any language**: Rust, Python, C# and C++ SDKs, run by the host or served remotely over gRPC.
- **Evidence you can keep**: Scoped records, typed stream captures, frozen schemas and sealed cycles.
- **Operators in the loop**: Prompts, live execution controls and explicit cleanup.
- **Self-contained reports**: HTML reports with plots, tables and media that open without a backend.
- **Remote access**: Pair operators and automation with a host through authenticated `.pair` files.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/screenshots/cycle-dark.png">
    <img src="assets/screenshots/cycle-light.png" alt="A test cycle in the Dokime desktop" width="800">
  </picture>
</p>

## Install

Dokime ships for Windows x64 and Linux x64. Every
[release](https://github.com/stokker-technologies/dokime/releases) attaches the
desktop installers, the command-line tool and the SDK packages.

### Command-Line Tool

Install the `dokime` command with [mise](https://mise.jdx.dev):

```sh
mise use -g "github:stokker-technologies/dokime[matching=dokime-cli]"
dokime --version
```

To pin it for one project instead, add it to the project's `mise.toml`:

```toml
[tools]
"github:stokker-technologies/dokime" = { version = "latest", matching = "dokime-cli" }
```

Use `version = "nightly"` to follow the latest build from `dev`.

### Desktop

Download and run the installer for your platform from the
[latest release](https://github.com/stokker-technologies/dokime/releases/latest):

| Platform | Asset |
| --- | --- |
| Windows | `dokime-<version>-x86_64-pc-windows-msvc-setup.exe` |
| Debian, Ubuntu | `dokime-<version>-x86_64-unknown-linux-gnu.deb` |
| Fedora, RHEL | `dokime-<version>-x86_64-unknown-linux-gnu.rpm` |

The Windows installer installs for the current user without administrator rights.
The desktop installers also put `dokime` on your PATH and include the default plugins.

## Quick Start

Create a Python plugin project and run it against a disposable host:

```sh
dokime plugin new my-project --lang python
cd my-project
mise trust
dokime plugin dev .
```

`dokime plugin new` writes a project with a plugin, a client and tests. `dokime plugin dev`
builds the plugin, starts a temporary host with it attached, prints the host's
endpoint and opens the desktop when it is installed. Pass `--no-desktop` to run
only the host. The host's data is removed when you stop it.
`dokime plugin check` builds the plugin and checks its declarations without a
host: identifiers, the operations templates call, the streams, records and
fields their documents read, and labels. Each starter's `mise run check` runs it,
and `dokime plugin bundle` refuses a plugin it finds errors in.

When the plugin is ready, bundle it and install it on a long-running host:

```sh
dokime plugin bundle . --out ../my-project.dokime
dokime server --endpoint 127.0.0.1:7000 --storage ./data
dokime --endpoint http://127.0.0.1:7000 plugin install ../my-project.dokime
```

Give an operator or a script access to that host with a pairing file:

```sh
dokime --endpoint http://127.0.0.1:7000 access pairing export --label Operator --out operator.pair
dokime --remote operator.pair status
```

Run `dokime --help` or `dokime <command> --help` for every command and option.

## SDKs

Each SDK authors plugins and drives a running host as a client.
`dokime plugin new <path> --lang <language>` creates a starter project for each of them.

| Language | Package | Install | Guide |
| --- | --- | --- | --- |
| Python 3.13+ | [`dokime-sdk`](https://pypi.org/project/dokime-sdk/) | `uv add dokime-sdk` | [Python SDK](sdk/python/README.md) |
| Rust | [`dokime`](https://crates.io/crates/dokime) | `cargo add dokime` | [Rust SDK](sdk/rust/README.md) |
| C# (.NET 10) | [`Dokime`](https://www.nuget.org/packages/Dokime) | `dotnet add package Dokime` | [C# SDK](sdk/csharp/README.md) |
| C++20 | `Dokime::Plugin`, `Dokime::Client` | [Release archive](https://github.com/stokker-technologies/dokime/releases) via `dokime plugin new <path> --lang cpp` | [C++ SDK](sdk/cpp/README.md) |

A Python plugin looks like this:

```python
import asyncio

from dokime_sdk import Plugin, Suite
from dokime_sdk.templates import Context, Document, Field, Record, Records, Section, TestTemplate, criterion, step


class Confirmation(Record):
    confirmed: Field[bool] = Field("Confirmed")


records = Records()
section = Section("Confirmation", cards=[records])
report = Document("Confirmation Report", sections=[section])


class ConfirmationTestTemplate(TestTemplate):
    records = (Confirmation,)
    execution_document = report
    cycle_document = report

    @step("Confirm")
    async def confirm(self, ctx: Context) -> None:
        answer = await ctx.prompt("Continue?", choices=["Yes", "No"])
        await ctx.record(Confirmation(confirmed=answer == "Yes"))

    @criterion("Confirmed")
    async def confirmed(self, ctx: Context) -> bool:
        return (await ctx.records(Confirmation, step=self.confirm).last()).confirmed


class CaptureSuite(Suite):
    templates = [ConfirmationTestTemplate]


class ExamplePlugin(Plugin):
    version = "0.1.0"
    suites = [CaptureSuite]


if __name__ == "__main__":
    asyncio.run(ExamplePlugin().serve())
```

## Contributing

Dokime is built with the tools pinned in [`mise.toml`](mise.toml):

```sh
git clone https://github.com/stokker-technologies/dokime.git
cd dokime
mise trust
mise install
mise tasks
mise run build
```

`mise run build -- --package dokime-cli` builds only the command-line tool, and
`mise run docs:serve` previews the documentation site. The SDKs have their own
tasks under `sdk/<language>`; run `mise -C sdk/python tasks` to list them.
`dokime plugin new <path> --lang <language> --from .` creates a starter that uses this
checkout's SDK.

Dokime is pre-1.0. APIs and storage formats can change between releases, and a
host refuses storage written by an incompatible version instead of migrating it,
so back up your data root and start a fresh one when you upgrade.

## About

Dokime is developed by [Stokker Technologies](https://stokkertechnologies.ch)
for engineering test workflows that need traceable measurements and evidence.
It is available under the [Apache-2.0](LICENSE) license.
