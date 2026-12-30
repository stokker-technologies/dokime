# Share Results

Dokime gives you two files. Send the **report** to people. Keep the **evidence** for programs, archives and audits.

| | Report | Evidence |
| --- | --- | --- |
| **File** | One HTML file | One ZIP |
| **Holds** | Results, limits, plots, notes and pictures | Everything: samples, records, logs, files and the report |
| **Opens in** | Any browser, without installing anything | Any program that reads SQLite and Arrow |

## Save a Whole Cycle

1. Open the cycle and click **Seal Cycle**. This closes it for good. Nobody can add a run, a note or a file afterwards.
2. Click **Download Report** or **Export Evidence**.

![The HTML report of a finished cycle](../../screenshots/report-light.png)

## Save One Run

A finished run has its own **Save Report** and **Export Evidence**. The cycle can stay open.

## Choose How Detailed Plots Are

A day of samples would make a huge report, so long lines are drawn with fewer points. You choose how many under **Settings >
Reports**. The evidence always holds every sample.

## Check That Nothing Was Changed

The archive lists a checksum for each file in it. This Python call compares them all and names the first file that differs:

```python
from dokime_sdk import Evidence

Evidence.open("evidence.zip").verify()
```

## Related

- [Analyze the Evidence](../../tutorials/analyze-evidence.md): load the samples into a data frame.
- [Evidence Archive](../../reference/evidence-archive.md): every file and table in the ZIP.
- [Run Tests From a Terminal](../automation/terminal.md#save-the-results): save both files without the app.
