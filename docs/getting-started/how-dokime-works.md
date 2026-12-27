# How Dokime Works

A few ideas explain the whole product: who does the work, what a test is made of and what is left when it ends.

## Host, Plugin and Client

```d2 title="A Client asks the Host, and the Host calls the Plugin"
direction: right
clients: Clients {
  app: Desktop App
  script: Script or CI
  cli: dokime Command
}
host: Host {
  runs: Schedules Runs
  store: Stores Evidence {shape: cylinder}
}
plugin: Plugin {
  tests: Your Tests
  drivers: Your Drivers
}
bench: Bench
clients -> host
host -> plugin
plugin -> bench
```

- The **host** schedules every run and stores its evidence. The desktop app starts one for you; a bench PC can run one
  without a screen.
- A **plugin** is a program you write. It holds your tests and talks to your instruments.
- A **client** starts and watches runs: the desktop app, the `dokime` command, a script or an
  [assistant](../guides/app/assistants.md). Several clients can follow one host at once.

Your plugin is a process of its own. A crash in an instrument driver ends the plugin, not the host, and the evidence written so
far is safe.

## Plugin, Suite and Template

A plugin lists **suites**, and a suite lists **templates**. A template is one test: its parameters, what it samples, its
steps and its criteria.

- **Steps** do the work, in order: set a load, wait, take a reading.
- **Observers** sample instruments in the background while the steps run.
- **Criteria** judge the result after the steps, each passing or failing on its own.
- A **document** lays out plots, tiles and tables, for the live view and the report alike.

## Case, Execution and Cycle

- A **case** is a template with its parameters filled in. A sweep over 60, 85 and 105 °C makes three cases.
- An **execution** is one run of a case. Run it again and you get another execution; the first one stays.
- A **cycle** groups the executions that belong together, such as everything you ran on one prototype.

```d2 title="One Template becomes many Executions"
direction: right
template: Template\nThermal Soak
case60: Case\n60 °C
case85: Case\n85 °C
cycle: Cycle\nEnclosure Rev C {
  a: Execution 1
  b: Execution 1
  c: Execution 2 (Re-Run)
}
template -> case60
template -> case85
case60 -> cycle.a
case85 -> cycle.b
case85 -> cycle.c
```

## Evidence

While a test runs, everything it produces is stored:

| Kind | What it is | Example |
| --- | --- | --- |
| **Stream** | Values sampled over time | Output voltage, ten times a second |
| **Record** | One row for something that happened | A protection trip, a finished load point |
| **Artifact** | A file | An oscilloscope picture, a device log |
| **Note** | A sentence from an operator or the test | "Cable 2 replaced" |
| **Traceability** | What was tested, with what | Versions, operator, serial number |

A finished execution is **sealed**. It becomes read-only, for the app and for every client. Sealing a cycle closes the
whole group, and then its report and evidence can be exported.

## Stop and Pause

**Stop** ends the current step and skips the rest. Cleanup still runs, so the bench is left safe, and the execution is
sealed with what it has. **Pause** holds the execution's clock: waits and sampling continue where they left off.

The [Glossary](../reference/glossary.md) lists every term in one place.
