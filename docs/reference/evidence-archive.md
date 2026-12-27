# Evidence Archive

An exported `evidence.zip` holds everything about a cycle or a run in formats other programs read. No part of it needs Dokime.

```text
evidence.zip
├── report.html                         The report of the cycle
├── evidence.sqlite3                    Records, steps, logs and notes of every run
└── executions/
    └── 01 Thermal Soak/
        ├── report.html                 The report of this run
        ├── telemetry/
        │   └── 001 thermal.part.arrow  Samples, one file per stream
        └── artifacts/                  Attached and captured files
```

## Open It

**In Python**, [`Evidence.open`](python-client.md#saved-results) gives back your own types.

**Samples** are [Arrow IPC](https://arrow.apache.org/docs/format/Columnar.html#ipc-file-format) files:

```python
import polars as pl

samples = pl.read_ipc("001 thermal.part.arrow").unnest("_storage", "payload")
```

This gives `position`, `sequence`, `source_time` in UTC, and one column per field.

**Everything else** is in SQLite:

```sql
SELECT e.label, json_extract(r.value, '$.load') AS load
FROM records r JOIN executions e ON e.id = r.execution
WHERE r.record_type = 'bench.load_point'
ORDER BY r.position;
```

## Tables

| Table or view | One row per | Columns |
| --- | --- | --- |
| `archive` | Archive | `format`, `subject`, `identifier`, `cycle` |
| `executions` | Run | `id`, `ordinal`, `directory`, `label`, `source`, `host`, `sealed_at`, `termination` and others |
| `records` | Record | `execution`, `position`, `step`, `record_type`, `source_ns`, `receipt_ns`, `value` |
| `steps` | Attempt of a step | `execution`, `step`, `attempt`, `started_ns`, `ended_ns`, `failed` |
| `logs` | Log line | `execution`, `position`, `severity`, `message`, `source_ns` |
| `issues` | Problem during the run, such as a gap | `execution`, `position`, `kind`, `detail` |
| `notes` | Note | `id`, `execution`, `note` |
| `files` | File in the archive | `path`, `execution`, `role`, `stream`, `media_type`, `size`, `sha256` |
| `schemas` | Stream or record type | `execution`, `kind`, `name`, `version` |
| `evidence` | Any event, in order | What the views above are made from |

- Times that end in `_ns` are nanoseconds since 1970, UTC.
- `value` is the record as JSON.
- `position` orders everything within a run.
- `termination` is 1 completed, 2 failed, 4 interrupted, 5 not run, 6 stopped.
- Columns not listed here hold Dokime's own encoding, which can change between releases. `format` is 2.
