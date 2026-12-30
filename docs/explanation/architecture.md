# Architecture

This page is for people who change Dokime itself. It shows how the parts fit together and which rules hold between them. To use
Dokime, [How Dokime Works](how-dokime-works.md) is enough.

## Processes

```d2 title="Everything goes through the host"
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

- The **host** is the only process that runs tests and writes evidence.
- **Plugins** are processes of their own. The host starts the installed ones and accepts others over the network.
- **Clients** all use the same operations. The app has no private way in, so a script can do whatever the app can. If the app isn't
  connected to another host, it starts one inside its own process.

[Harmos](https://github.com/stokker-technologies/harmos), our library for services and plugins, provides the gRPC transport, plugin
supervision, clocks and storage writer.

## Rules

These rules hold everywhere. If your change breaks one, explain why in the pull request and update this page.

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

## Who Decides What

The host drives the [life of a test](life-of-a-test.md) from start to seal. A plugin only answers calls: build this case, run this
step, judge this criterion. It never decides what comes next. That's why a plugin that hangs or crashes can't leave a run half
finished.

## Storage

Records, steps and notes are rows in SQLite. Samples are Arrow files, one series per stream, because there are many of them and
plots read them by column. The host gathers writes and sends them to the disk about twice a second, so a busy stream doesn't wear
out the drive. An [export](../reference/evidence-archive.md) is a separate format that other programs can read.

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
