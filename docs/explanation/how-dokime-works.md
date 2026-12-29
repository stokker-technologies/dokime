# How Dokime Works

A bench test needs three things: something that drives the instruments, something that keeps the results, and something people
can look at. Many teams put all three into one script. When the script crashes, the results are gone, and nobody could watch the
test from their desk.

Dokime splits these jobs between separate programs. This page explains them, and the words you meet everywhere else.

## Three Programs

```d2 title="A client asks the host, and the host calls the plugin"
direction: right
clients: Clients {
  app: Desktop App
  script: Script or CI
  cli: dokime Command
}
host: Host {
  runs: Runs Tests
  store: Keeps Results {shape: cylinder}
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

- The **plugin** is the program you write. It holds your tests and talks to your instruments.
- The **host** runs those tests and keeps the results. The desktop app starts one for you. A bench PC can run one without a
  screen.
- A **client** tells the host what to do and shows what happens. The desktop app is a client. So are the `dokime` command, a
  script and an [assistant](../guides/app/assistants.md).

The separation pays off when something goes wrong. If an instrument driver crashes, it takes the plugin down but not the host, and
everything measured so far is safe. If you close a script or lose the network, the host carries on. And several people can watch
the same test at once.

## What a Test Is Made Of

A test is written as a **template**. The word fits because it still has blanks: its **parameters**, such as a target temperature.

- **Steps** do the work, one after the other: set a load, wait, take a reading.
- **Observers** sample instruments in the background while the steps run.
- **Criteria** judge the results at the end.
- A **document** says how to show the results, as plots, tiles and tables.

Related templates form a **suite**, and a plugin holds one or more suites.

## From Test to Result

Filling in the parameters turns a template into a **case**. Running the case gives you an **execution**, which the app also calls
a run. If you run the case again, you get another execution, and the first one stays as it was. A **cycle** collects the
executions that belong together, for example everything you tested on one prototype.

```d2 title="One template becomes many executions"
direction: right
template: Template\nThermal Soak
case60: Case\n60 °C
case85: Case\n85 °C
cycle: Cycle\nEnclosure Rev C {
  a: Execution 1
  b: Execution 1
  c: Execution 2
}
template -> case60
template -> case85
case60 -> cycle.a
case85 -> cycle.b
case85 -> cycle.c
```

In this picture someone tested an enclosure at two temperatures and repeated the hotter one. The cycle holds all three results,
including the one that made them repeat it.

## What Is Left at the End

Everything an execution produces is its **evidence**: the measurements, the files, the notes, the judgments. When the execution
ends, the host **seals** it, and from then on nobody can change it. [Evidence](evidence.md) explains why, and what is in it.

## Read On

- [Life of a Test](life-of-a-test.md): what happens between Start and the result.
- [How Results Are Decided](results.md): what makes a run pass.
- [Glossary](../reference/glossary.md): every term in one sentence.
