# Evidence

Imagine someone asks you in two years why a unit was accepted. A line saying "passed" won't help. You need the measured values, the
limits that applied that day, the version of the test, and some reason to believe that nobody touched the numbers since. Dokime calls
all of that **evidence**, and collects it while the test runs.

## What It Consists Of

| Kind | What it is | Example |
| --- | --- | --- |
| **Stream** | Values sampled over time | The output voltage, twenty times a second |
| **Record** | One row for something that happened | A protection trip, a finished load point |
| **File** | A file from the test or the device | An oscilloscope picture, a log |
| **Note** | A sentence from an operator or the test | "Cable 2 replaced" |
| **Verdict** | A criterion, with each value and its limits | Lowest voltage 11.94 V, at least 11.88 V |
| **Traceability** | What was tested, and with what | Serial number, firmware, instrument, plugin version |

## Why Streams and Records Are Separate

A stream describes a quantity that always has a value, whether you look or not. You sample it on a schedule, plot it as a line, and
ask for its average. A record describes an event. It has a moment, not a duration, and there may be none at all.

Keeping them apart avoids a common trap: a table with a voltage every 50 ms and a column "trip" that is empty 20,000 times.

## Why Finished Runs Are Locked

When a run ends, Dokime **seals** it. After that nobody can add a note, rename it, upload a file or change a value, neither in the
app nor from a script.

This is stricter than it needs to be on a good day. A forgotten note can't be added later. But it gives whoever reads the result a
simple guarantee: this is what was there when the test ended. If something was wrong, run the test again. The new run stands next to
the old one, and both tell the truth.

Sealing a **cycle** closes the whole group in the same way. Only then can you save its report, because a report of an open cycle
would be out of date as soon as someone adds a run.

:::note
Sealing protects against changes through Dokime. It isn't a signature, and it can't stop someone who edits files on the disk. For
evidence that has to stand up to that, export it and store it where only the right people can write.
:::

## Why Gaps Stay Visible

Sometimes samples are missing: a cable was loose, or the PC was too busy. Dokime doesn't fill the hole or draw a line across it. It
stores a **gap**, and the plot shows a break. A straight line would claim that the signal was quiet, when really nobody knows.

## Where It Lives

The host keeps the evidence in its own folder and format, which can change between versions. For keeping, there are two exports. The
**report** is one HTML file that any browser opens. The **evidence archive** is a ZIP of SQLite and Arrow files, which many programs
read without Dokime.

## Related

- [Share Results](../guides/app/reports-and-evidence.md): save both files.
- [Measure With Streams and Records](../guides/tests/measurements.md): store your own data.
- [Evidence Archive](../reference/evidence-archive.md): what is in the ZIP.
