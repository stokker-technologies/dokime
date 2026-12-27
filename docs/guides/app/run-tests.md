# Run a Test

From picking a test to a finished run, in the desktop app.

## Pick a Test

**Library** lists the tests your plugins provide, grouped by suite. Search narrows the list. If a suite is unavailable, its
plugin is not running: open **Settings > Plugins** to see why.

![The Library with its suites and tests](../../screenshots/library-light.png)

## Set the Parameters

Picking a test opens its parameters. Leave a field empty to use its default. Type several values, separated by commas, to
run the test once for each:

![The parameters of a test, with three load currents entered as a list](../../screenshots/configure-light.png)

Lists in several fields are combined. Three currents and two supplies make six cases.

## Add It to a Cycle

Cases go into a **cycle**, the folder for runs that belong together. Choose an open cycle or click **New Cycle**.

Added cases wait for you to start them, one at a time. **Continue Automatically** starts them as soon as they are added.

:::caution
Cases started together run at the same time. Leave **Continue Automatically** off when they share an instrument, or run
them in order [from a script](../../tutorials/automate.md).
:::

## Watch It Run

Open the execution and click **Start**. Steps, criteria and plots fill in as the test runs.

| Button | |
| --- | --- |
| **Pause** | Holds the test's clock. Waits and sampling go on from the same point when you click **Resume** |
| **Stop** | Ends the current step and skips the rest. The test still cleans up, and what was measured is kept |

A question from the test appears on the page and as a notification. See the [prompt guide](../tests/prompts.md) for what
test authors can ask.

![A paused run asking the operator to inspect a charger](../../screenshots/prompt-light.png)

## Add a Note

**Operator Notes** keep what the instruments can't see, such as "Cable 2 replaced". Write them while the run is open: a
finished execution is read-only.

## Run It Again

**Re-Run** starts the same case with the same parameters as a new execution. The earlier one stays as it is.

![One finished execution with its parameters, steps, criteria and notes](../../screenshots/execution-light.png)

## Next

- [Compare Runs](compare-runs.md)
- [Reports and Evidence](reports-and-evidence.md)
- [Keyboard Shortcuts](../../reference/shortcuts.md)
