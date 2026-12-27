# Architecture

How Dokime is put together, for people who change it. To use it, [How Dokime Works](../getting-started/how-dokime-works.md) is
enough.

## Processes

```d2 title="Everything goes through the Host"
direction: right
clients: Clients {
  desktop: Desktop App
  mcp: Assistant Interface
  cli: dokime Command
  sdk: Scripts
}
host: Host {
  operations: Operations
  runtime: Scheduler
  storage: Storage {shape: cylinder}
  operations -> runtime
  operations -> storage
  runtime -> storage
}
plugins: Plugins {
  own: Your Plugins
  sidecars: Bundled Plugins
}
clients -> host
host -> plugins
```

- The **host** is the only process that schedules runs and writes evidence.
- **Plugins** are separate processes. The host starts installed ones and accepts others over the network.
- **Clients** have no private way in. The app, the command, assistants and scripts call the same operations. The app starts a
  host inside its own process when it is not connected to another one.

[Harmos](https://github.com/stokker-technologies/harmos), our library for services and plugins, provides the gRPC transport, plugin
supervision, clocks and storage writer.

## Rules

These hold everywhere. A change that breaks one needs a good reason and an update here.

| Rule | Why |
| --- | --- |
| The host owns the order of steps, retries, stopping and cleanup | A plugin that crashes or hangs cannot leave a run undecided |
| A sealed execution or cycle never changes | A report must mean the same next year |
| A case is built from its parameters alone | It can be built again when it runs, or on another PC |
| Missing samples are recorded as gaps | Nobody mistakes a hole for a quiet signal |
| Views never wait for writes, seals or exports | An operator has to see the bench at all times |
| The live view and the report draw from the same document and data | What was approved on screen is what gets handed over |
| Interfaces know streams, records and parameters, never particular names | Dokime fits benches it has never seen |
| Protocol, storage and API may break before 1.0 | Carrying old forms costs more than it saves now |

## Life of an Execution

1. A client creates cases. The plugin turns parameters into steps and criteria, without touching hardware.
2. The host starts the execution, calls the test's `initialize` and begins sampling.
3. Steps run in order. One that fails skips the rest.
4. Criteria are judged on the stored evidence.
5. `cleanup` runs, whatever happened before.
6. The host writes the remaining samples, builds the report and seals the execution.

## Storage

Records, steps and notes are rows in SQLite. Samples are Arrow files, one series per stream, because they are large and read by
column. Writes are gathered and reach the disk about twice a second. An [export](../reference/evidence-archive.md) is a separate
format that other programs can read.

The storage format has a version. A host refuses a folder of another version, and offers to back it up and start empty.

## Source

| Folder | |
| --- | --- |
| `proto/` | The protocol between host, plugins and clients |
| `crates/dokime-runtime` | The host: scheduling, plugins, network |
| `crates/dokime-operations` | The operations clients call |
| `crates/dokime-storage` | Evidence, queries and archives |
| `crates/dokime-desktop` | The desktop app |
| `crates/dokime-cli` | The `dokime` command |
| `crates/dokime-mcp` | The interface for assistants |
| `crates/dokime-plots`, `crates/dokime-presentation` | Plots and layout, shared by the app and the report |
| `crates/dokime-report` | The HTML report |
| `crates/dokime-packaging` | Plugin bundles and installers |
| `sdk/` | The SDKs for Python, Rust, C# and C++ |
| `plugins/` | Bundled plugins. Nothing outside tests and benchmarks refers to them |
| `sites/docs`, `docs/` | This site and its pages |
| `tools/` | Build, test and release tasks |
