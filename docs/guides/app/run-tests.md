# Run a Test

This guide takes you from choosing a test to a finished run in the desktop app. You don't need to know how the test was
written.

## Choose a Test

**Library** lists the tests your plugins offer, grouped by suite. Type in the search field to narrow the list.

![The Library with its suites and tests](../../screenshots/library-light.png)

If a suite is unavailable, its plugin isn't running. **Settings > Plugins** tells you why.

## Set the Parameters

Choosing a test opens its parameters. A field you leave empty keeps its default. To run the test several times with different
values, type them into one field, separated by commas:

![The parameters of a test, with three load currents entered as a list](../../screenshots/configure-light.png)

If you do that in several fields, Dokime combines them. Three currents and two supply voltages make six runs.

## Add It to a Cycle

A **cycle** collects runs that belong together, such as everything you test on one prototype. Choose an open cycle or click
**New Cycle**.

The new runs wait until you start them. If you turn on **Continue Automatically**, they start as soon as you add them.

:::caution
Runs that start automatically run at the same time. Leave it off if they share an instrument, and start them one after the
other. A [script](../automation/scripts.md#run-several-cases-together) can do that for you.
:::

## Start and Watch It

Open the run and click **Start**. Steps, plots and criteria fill in while the test works.

- **Pause** stops the test's clock. When you click **Resume**, waiting and sampling go on from the same point.
- **Stop** ends the current step and skips the rest. The test still cleans up, for example by switching off the output, and you
  keep everything it measured.

If the test asks you something, the question appears on the page and as a notification.

![A paused run asking the operator to inspect a charger](../../screenshots/prompt-light.png)

## Write Down What You See

Use **Operator Notes** for what no instrument measures, such as "Cable 2 replaced". Write them while the test runs, because a
finished run can't be changed any more. That is on purpose: whoever reads the result later can rely on it.

## Run It Again

**Re-Run** starts the same test with the same parameters. The earlier run stays as it is.

![One finished run with its parameters, steps, criteria and notes](../../screenshots/execution-light.png)

## Next

- [Compare Runs](compare-runs.md)
- [Share Results](reports-and-evidence.md)
- [How Results Are Decided](../../explanation/results.md): what Passed, Failed, Completed and Interrupted mean
- [Keyboard Shortcuts](../../reference/shortcuts.md)
