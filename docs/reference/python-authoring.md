# Python Authoring

The names a Python plugin uses, and where to read about each. The heading says which module to import them from.

## `dokime_sdk`

| Name | |
| --- | --- |
| `Plugin` | The program. [Attributes](#plugin) below |
| `Suite` | A group of tests: `identifier`, `label`, `templates` |
| `Lane(name, serial=True)` | [Limits how many operations run at once](../guides/plugins/operations.md#take-turns-on-a-device) |
| `TraceabilityEntry(label, value)` | One line about what was tested. Also `identifier`, `unit`, `section`, `source` |

### Plugin

| Attribute | |
| --- | --- |
| `identifier`, `label` | From the class name, unless set |
| `description`, `tags`, `attributes` | Shown in the app |
| `version` | From the installed package, unless set |
| `suites` | The tests |
| `observers` | Observers that run outside a test |
| `operations`, `lanes` | [Operations](../guides/plugins/operations.md) |
| `settings`, `secrets`, `resources` | [Settings and secrets](../guides/plugins/settings-and-secrets.md), and [connections](../guides/plugins/connect-devices.md) |
| `failure` | Turns your own exceptions into an `OperationError` |

Override `async initialize(ctx)` and `async finalize(ctx)` to act when the plugin starts and stops, and `traceability(ctx)` to
describe the bench. `Plugin().serve()` runs the plugin.

## `dokime_sdk.templates`

### The Test

| Name | |
| --- | --- |
| `TestTemplate` | One test. [Attributes](#testtemplate) below |
| `@step(label)` | A step. Also `identifier`, `repeatable`, `policy`, `replay_safe` |
| `@criterion(label)` | [A criterion](../guides/tests/criteria.md). Also `identifier`, `policy`, `replay_safe` |
| `@materialize` | [Chooses the steps from the parameters](../guides/tests/parameters.md#choose-steps-from-the-parameters) |
| `Case(steps, criteria, streams)` | What `@materialize` returns |
| `Step(label, handler)`, `Criterion(label, handler)` | One entry of a `Case`. Also `identifier`, `arguments` |
| `Check(label, value)` | A judged value: `min`, `max`, `equals`, `unit` |

### TestTemplate

| Attribute | |
| --- | --- |
| `identifier`, `label` | From the class name, unless set |
| `parameters` | An annotation that names your `Parameters` class |
| `observers` | Observers that sample while the test runs |
| `streams` | Streams that steps write |
| `records` | Records that steps write |
| `execution_document`, `cycle_document` | [Documents](../guides/tests/documents.md) |

Override `async initialize(ctx)` to prepare before the first step, and `async cleanup(ctx)` to leave the bench safe. Cleanup
runs however the test ends.

### Inputs and Prompts

| Name | |
| --- | --- |
| `Parameters` | A class of [parameters](../guides/tests/parameters.md) |
| `Parameter(label)` | `unit`, `default` or `sweep`, `choices`, `min`, `max`, `min_items`, `max_items`, `media_types` |
| `LoadParameters.load` | The parameter in a document, for plots and tiles |
| `File.asset(path)` | A file shipped with the plugin |
| `Prompt` | A class that is [a form](../guides/tests/prompts.md) |
| `PromptCancelled` | Raised when the operator cancels |

### Data

| Name | |
| --- | --- |
| `Stream`, `Record` | A class of [sampled values, or of events](../guides/tests/measurements.md) |
| `Field(label)` | `unit`, `default` |
| `Observer` | `streams`, `records`, `interval`, `interval_setting`, `strict`; `sample(ctx)`, `close()` |
| `TextObserver` | [Searches log lines](../guides/tests/files-and-logs.md#search-a-log): `source`, `patterns`, `encoding` |
| `BinaryObserver` | Receives the new bytes of a file: `source`, `sample(ctx, data)` |
| `Source` | `plugin(path)`, `host(path)`, `ftp(url)`, each with `include`, `exclude`; `.newest()` |
| `UInt64` | A counter past the range of a signed 64-bit integer |
| `Termination` | `COMPLETED`, `FAILED`, `INTERRUPTED`, `NOT_RUN`, `STOPPED`. In `ctx.termination` during `cleanup` |

### Documents

| Name | |
| --- | --- |
| `Document(label, sections)` | [A page](../guides/tests/documents.md) |
| `Section(label, cards)` | Also `sections`, `repeat`, `collapsed`, `identifier` |
| `Layout(widths, cards)` | Cards side by side. Also `columns`, `rows` |
| `Summary(label, tiles)`, `Tile(label, value)` | Figures as tiles |
| `Text(label, markdown)` | Markdown |
| `Records(label)`, `Traceability(label)` | Tables of records, and of versions and serial numbers |
| `Repeat(value)` | One section per distinct value. Also `label_template`, `order_by` |

[Plot Kinds](plots.md) lists the plots.

### Context

Every step, criterion, `initialize` and `cleanup` receives a context, `ctx`.

| Call | |
| --- | --- |
| `await ctx.record(row)` | Writes a record |
| `await ctx.sample(stream, rows, interval=)` | Writes many samples at once |
| `await ctx.statistics(field, step=)` | `count`, `min`, `max`, `first`, `last`, `sum`, `mean`, `stddev`, `median`, `p05`, `p95`, `p99` |
| `ctx.records(record, step=)` | The records so far: `read()`, `last()`, `count()` |
| `ctx.samples(stream, step=)` | The samples so far: `count()` |
| `await ctx.prompt(question, choices=)` | Asks the operator |
| `await ctx.note(text)` | Adds a note |
| `await ctx.artifact(name, content, caption=)` | Attaches bytes or a file |
| `ctx.copy`, `ctx.stream`, `ctx.mirror` | [Capture files](../guides/tests/files-and-logs.md) |
| `await ctx.document(part, section=)` | Adds a section or card to the document |
| `await ctx.progress(completed, total, label=)` | Shows a progress bar |
| `await ctx.traceability(entry)` | Records what was tested |
| `await ctx.sleep(seconds)`, `await ctx.now()` | The test's clock |
| `await ctx.operation(request)` | Calls an operation |
| `ctx.subscribe(stream, max_item_bytes=)` | Follows a stream |
| `await ctx.resource(type)` | An open connection |
| `ctx.settings(type)`, `await ctx.secret(secret)` | A setting, a secret |
| `await ctx.environment()` | The environment variables of the host |

## `dokime_sdk.operations`

| Name | |
| --- | --- |
| `@operation(identifier)` | Declares an [operation](../guides/plugins/operations.md). Also `visibility`, `policy`, `description`, `replay_safe`, `lane` |
| `Request[Reply]`, `Model` | Base classes of its request and reply |
| `Visibility` | `PRIVATE`, `PROTECTED`, `PUBLIC` |
| `OperationPolicy` | `timeout`, `attempt_timeout`, `cancellation_timeout`, `retries` |
| `RetryPolicy` | `total_attempts`, `initial`, `maximum` |
| `OperationError(kind, message, action=)` | A failure that says whether trying again can help |
| `Settings` | A class of settings |
| `Setting` | `text`, `integer`, `number`, `flag`, `duration`, each with `default`, `min`, `max`, `choices`, `required`, `description` |
| `Secret(label, identifier=)` | A password kept in the system's credential store |
| `Resource` | A connection: `open(ctx)`, `close()` |

Observers, operations and plugin hooks receive this module's `Context`. It has `record`, `operation`, `resource`, `settings`,
`secret`, `sleep`, `now` and `subscribe`.
