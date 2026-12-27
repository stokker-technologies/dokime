# Assistant Tools

The tools an [assistant](../guides/app/assistants.md) gets when it connects. Each is an operation of the host.

## Read

| Tool | |
| --- | --- |
| `Status/Get`, `status.Logs/List` | The host's health and log |
| `Suites/List`, `Suites/Get` | Suites, with their tests and parameters |
| `Cases/List` | Cases of a cycle |
| `Cycles/List`, `Cycles/Get` | Cycles and their executions |
| `Executions/List`, `Executions/Get` | Executions, with state, outcome and progress |
| `Executions/Parameters`, `Executions/Steps` | Inputs, steps and criteria of one execution |
| `Prompts/List`, `Prompts/Get` | Questions waiting for the operator |
| `Evidence/Statistics` | Minimum, maximum, mean and percentiles of a field |
| `evidence.Samples/List`, `evidence.Records/List` | Samples and records |
| `evidence.HealthEvents/List` | What went wrong with streams and files |
| `evidence.Traceability/Get`, `evidence.Notes/List` | Versions and serial numbers, notes |
| `content.Artifacts/List` | Files |

## Change

| Tool | |
| --- | --- |
| `Cases/Create` | Makes cases from a test and its parameters |
| `Cycles/Create`, `Cycles/Seal` | Creates a cycle, closes it for good. A cycle that continues automatically starts all its runs at the same time |
| `Executions/Create`, `Executions/Start` | Adds a run, starts it |
| `executions.Commands/Create` | Runs the next step of an execution that waits before each one |
| `Executions/Stop` | Stops a run. Cleanup still runs |
| `prompts.Answers/Create` | Answers a prompt |
| `evidence.Notes/Create` | Adds a note |

Assistants see which tools only read, so most ask you before they use one that changes something.

## Your Own

Every operation of your plugins with [`Visibility.PUBLIC`](../guides/plugins/operations.md) is a tool too. Its `description` is
what the assistant reads, so say there what it does to the bench.
