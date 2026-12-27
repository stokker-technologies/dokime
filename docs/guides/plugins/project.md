# Project Structure

A plugin is a normal project in your language, with a `dokime.toml` that tells Dokime how to build and start it.

## Create It

```sh
dokime plugin new my-project --lang python
```

```text
my-project/
├── dokime.toml            Name, version and start command
├── mise.toml              Tools and tasks
├── pyproject.toml         Dependencies
├── src/my_project/
│   ├── __main__.py        A client that runs the tests
│   └── plugin/
│       ├── __init__.py    The plugin: its suites, operations and settings
│       ├── __main__.py    Starts the plugin
│       ├── operations/
│       └── suites/        One folder per suite, one file per test
└── tests/
```

The other languages follow the same layout.

## Declare the Plugin

The plugin class lists what it offers. Nothing is found by scanning, so what you list is what operators see.

```python
from dokime_sdk import Plugin, Suite


class ClimateSuite(Suite):
    templates = [ThermalSoak]


class ChamberPlugin(Plugin):
    suites = [ClimateSuite]
```

Names come from the classes: this is the plugin `chamber`, the suite `climate` and the test `thermal_soak`, stored as
`chamber.climate.thermal_soak`. Set `identifier` or `label` to choose others. Results refer to identifiers, so keep them once
you have data.

## Work on It

| Command | |
| --- | --- |
| `dokime plugin dev .` | Build it and open it on a temporary host |
| `dokime plugin check .` | Check every declaration without running a test |
| `mise run test` | Run its tests |
| `mise run check` | Lint, types and declarations |

After a change, stop `dokime plugin dev` with Ctrl+C and start it again.

## Next

- [Operations and Settings](operations.md)
- [Connect Devices](connect-devices.md)
- [Package and Install](package.md)
- [`dokime.toml`](../../reference/manifest.md)
