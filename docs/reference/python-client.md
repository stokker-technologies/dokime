# Python Client

Everything a script can do with a host. [Automate a Test](../tutorials/automate.md) shows it in use. Import the names from
`dokime_sdk`.

## Connect

```python
client = await connect("lab.pair")
...
await client.close()
```

| Argument | |
| --- | --- |
| `target` | An access file or an address such as `http://127.0.0.1:7000`. Without one, `DOKIME_REMOTE` |
| `operator` | The name stored with runs and notes |
| `connect_timeout` | Seconds to wait for the host. 30 |
| `reconnect_timeout` | Seconds to keep trying after the connection drops. 600 |

## Client

| Call | |
| --- | --- |
| `await client.run(Template, parameters, answers=)` | Runs one case and returns its [saved result](#saved-results) |
| `await client.run_all(Template, [parameters, ...], answers=)` | Runs several cases and returns a list |
| `await client.cycle(label=)` | Creates a cycle |
| `await client.operation(id, payload)` | Calls an operation of a plugin |
| `client.on_prompt(handler)` | Answers prompts: the handler takes a `PromptQuestion` and returns a `PromptAnswer` |
| `await client.plugins.register(plugin)` | Serves a plugin from this script |
| `await client.plugins.get(id)` | A plugin's `label`, `version` and `state` |
| `await client.cases.create(Template, [parameters, ...])` | Creates cases. Without parameters, the template's defaults and sweeps |
| `await client.cases.templates()` | The tests the host offers |
| `await client.cycles.get(id)`, `client.cycles.list(text=)` | Finds cycles. Loop over `list` with `async for` |
| `await client.executions.get(id)`, `client.executions.list(cycle=, template=, state=)` | Finds executions |

## Cycle

| Call | |
| --- | --- |
| `await cycle.execution(case)` | Adds a run of a case |
| `await cycle.note(text)`, `await cycle.artifact(name, content)` | Adds a note or a file |
| `await cycle.seal()` | Closes the cycle for good |
| `await cycle.save(folder)` | Writes `report.html` and `evidence.zip`, and returns both paths |
| `await cycle.report()`, `await cycle.evidence()` | The same two as bytes |

## Execution

| Call | |
| --- | --- |
| `async for progress in execution.run()` | Starts the run and follows it |
| `await execution.start()`, `execution.watch()` | Starts without following, follows without starting |
| `await execution.stop()` | Stops it. Cleanup still runs |
| `await execution.seal()` | Waits for the end and returns the `Outcome` |
| `await execution.outcome()` | `status` and what decided it |
| `await execution.criteria()` | Each criterion with its checks |
| `await execution.parameters()`, `.notes()`, `.artifacts()` | What the run holds |
| `execution.records(Trip)`, `execution.samples(Rail)` | [Queries](#queries) |
| `await execution.statistics(Rail.voltage, step=)` | Minimum, maximum, mean, percentiles |
| `execution.on_record(Trip, handler)`, `execution.on_sample(Rail, handler, latest=True)` | Calls you for each new row |
| `await execution.note(text)`, `await execution.artifact(name, content)` | Adds a note or a file while it runs |

A step is named by its identifier here, as in `step="soak"`.

## Queries

| Call | |
| --- | --- |
| `await query.read(limit=)` | A list of rows. Each has a `value`, a `sequence` and `timestamp_ns` |
| `await query.count()`, `await query.last()` | The number of rows, the newest value |
| `query.pages()` | Lists of rows, for more than fits in memory |
| `query.follow()` | Rows as they arrive, until the run ends |
| `await query.to_polars()` | Samples as a data frame: `sequence`, `timestamp`, then your fields |

`samples` also takes `fields=[Rail.voltage]` and `between=(start, end)`.

## Saved Results

`client.run` returns one, and `Evidence` reads them from a ZIP without a host:

```python
evidence = Evidence.open("results/evidence.zip")
evidence.verify()
for run in evidence.executions:
    print(run.parameters, run.outcome.status)
```

`verify` compares every file with its checksum. A saved run has the same data as an `Execution`, already loaded:
`run.outcome`, `run.criteria`, `run.parameters`, `run.notes` and `run.artifacts` are plain attributes, and
`run.samples(Rail).to_polars()`, `run.records(Trip).read()` and `run.statistics(Rail.voltage)` need no `await`.

Without the plugin's code, ask for data by its saved name. `run.record_types` and `run.streams` list the names, and the rows
are dictionaries. To get typed rows, declare a class with the same fields as the saved ones and pass it as `row_type`:

```python
from dokime_sdk.templates import Field, Record


class Trip(Record):
    reason: Field[str] = Field("Reason")


rows = run.records("bench.trip").read()
trips = run.records("bench.trip", row_type=Trip).read()
```

## Results

| Type | Values |
| --- | --- |
| `ResultStatus` | `PENDING`, `PASSED`, `FAILED`, `BLOCKED` |
| `Termination` | How the run ended: `COMPLETED`, `FAILED`, `INTERRUPTED`, `NOT_RUN`, `STOPPED`. `run.outcome.termination` holds it for a run without a result |
| `CriterionStatus` | `PENDING`, `PASSED`, `FAILED`, `ERRORED`, `NOT_EVALUATED` |
