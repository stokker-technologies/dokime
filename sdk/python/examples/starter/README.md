# Starter Project

A Dokime plugin with a confirmation suite, an echo operation and a client that
runs the suite and saves its evidence.

## Set Up

```sh
mise trust
mise run build
cp .env.example .env
```

`mise run build` installs the project and its tools with `uv sync`. In `.env`,
set `DOKIME_REMOTE` to the address of a running Dokime host or to an exported
`.pair` file.

## Run

| Command | What it does |
| --- | --- |
| `mise run dev` | Starts a disposable host with the plugin attached. |
| `mise run run` | Registers the plugin with `DOKIME_REMOTE`, runs the capture suite and saves its evidence. |
| `uv run python -m starter_project.plugin` | Serves only the plugin and prints its address. |
| `mise run test` | Checks the plugin's description and runs its suite in a throwaway Dokime. |

The client asks the operator a question: answer it in the desktop or with
`dokime execution prompt answer`. While the suite runs it samples a temperature
every 100 ms. When the cycle is sealed, the client saves its evidence as
`_output/YYYY-MM-DD_HH-MM-SS.zip`, named after the cycle's creation time. The ZIP
holds `report.html`, `evidence.sqlite3` (every execution's evidence, records,
logs and issues, readable in any SQLite browser) and one folder per execution
with its report, Arrow telemetry, media and artifacts.

## Bundle

```sh
dokime plugin bundle . --out ../starter-project.dokime
```

Install the bundle on a host with `dokime plugin install`.
