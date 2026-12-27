# Compare Runs

See what changed between prototypes, firmware versions or operators.

## Plot Several Runs Together

Open a cycle. Its **Cycle Document** draws one trace per run and one table row per run, when the test declares a
[cycle document](../tests/documents.md#one-run-or-the-whole-cycle). Select a case in the sidebar to see only its runs.

To compare two prototypes this way, run both in the same cycle.

## Put Results Side by Side

1. Open **Cycles** and tick two or more executions. Search and the **Status**, **Date** and **Archived** filters help to
   find them.
2. Click **Compare**.

Each run gets a column with its result, operator and parameters. Values that differ are highlighted.

![Three runs side by side, with different currents and results highlighted](../../screenshots/comparison-light.png)

## Look Closer at a Plot

| | |
| --- | --- |
| Drag | Zoom into the area |
| Shift and drag, or drag with the middle button | Move the view |
| Double-click | Show everything again |
| Click | Lock the cursor, also in the other plots. Click again to release it |
| Click a legend entry | Hide or show that trace. Double-click shows only that one |

The window buttons above the plots show the last second, ten seconds, minute, five minutes or hour, or **All**. The
buttons on a plot change its settings, copy it as a picture or download it, and the statistics table gives the numbers
behind each trace.

For anything beyond that, [load the evidence into a data frame](../../tutorials/analyze-evidence.md).
