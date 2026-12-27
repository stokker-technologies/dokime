# Reports and Evidence

Dokime gives you two files: a report to read, and an archive with the raw data.

| | Report | Evidence |
| --- | --- | --- |
| File | One HTML file | One ZIP |
| For | People | Scripts, archives, audits |
| Holds | Results, limits, plots, notes, media | Everything: records, samples, logs, files and the report |
| Opens in | Any browser | Any tool that reads SQLite and Arrow |

## Export a Cycle

1. Open the cycle and click **Seal Cycle**. Sealing is final: no run, note or file can be added afterwards.
2. Click **Download Report** or **Export Evidence**.

![The HTML report of a finished cycle](../../screenshots/report-light.png)

## Export One Run

A finished execution has its own **Save Report** and **Export Evidence**. The cycle can stay open.

## From the Command Line

```sh
dokime --remote lab.pair cycle seal <cycle>
dokime --remote lab.pair cycle report <cycle> --out report.html
dokime --remote lab.pair cycle export <cycle> --out evidence.zip
```

`dokime cycle list` prints the identifiers.

## Large Runs

Reports draw long streams with fewer points, so the file stays small. Set how many and by which method under **Settings >
Reports**. The evidence archive always holds every sample.

## Check an Archive

An archive carries the SHA-256 of each file. In Python, `verify` compares them all and names a file that differs:

```python
from dokime_sdk import Evidence

Evidence.open("evidence.zip").verify()
```

[Evidence Archive](../../reference/evidence-archive.md) describes what is inside.
