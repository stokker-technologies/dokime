# Documents

A document lays out the result of a test: plots, tiles, tables and text. You write it once. The app shows it live, and the
report shows the same.

```python
from dokime_sdk.templates import Document, Field, Record, Records, Section, Stream, Summary, Text, Tile, TimeSeries


class Rail(Stream):
    voltage: Field[float] = Field("Output Voltage", unit="V")


class LoadPoint(Record):
    load: Field[float] = Field("Load", unit="A")


setup = Text("Setup", "Probe on the output connector, **20 MHz** bandwidth limit.")
figures = Summary(tiles=[Tile("Lowest", Rail.voltage.min()), Tile("Highest", Rail.voltage.max())])
rail = TimeSeries("Rail", y=[Rail.voltage], markers=[LoadPoint])

report = Document(
    "Load Test",
    sections=[
        Section("Setup", cards=[setup]),
        Section("Output", cards=[figures, rail]),
        Section("Load Points", cards=[Records()]),
    ],
)
```

Parameters, steps, criteria, notes and media are always shown, so a document only holds what is particular to the test.

## Cards

| Card | |
| --- | --- |
| Any [plot](plots.md) | |
| `Summary` | Figures as tiles |
| `Records` | Every record of the run, as tables |
| `Text` | Markdown |
| `Traceability` | Versions, serial numbers and operator |
| `Layout` | Cards side by side |

## Side by Side

A section has twelve columns, and each card says how many it takes:

```python
section = Section(
    "Output",
    cards=[TimeSeries("Voltage", y=[Rail.voltage], columns=8), TimeSeries("Detail", y=[Rail.voltage], columns=4)],
)
```

`Layout` makes a grid of its own, with relative widths:

```python
from dokime_sdk.templates import Layout

grid = Layout(widths=[2, 1], cards=[rail, figures])
```

## One Run or the Whole Cycle

A template can declare two documents:

```python
class LoadTest(TestTemplate):
    execution_document = report
    cycle_document = report
```

The **execution document** shows one run. The **cycle document** covers every run of the test in the cycle: plots draw one
trace per run and tiles become a table. Use the same document for both, or write a shorter one for the cycle.

## Repeat a Section

`Repeat` makes one section per distinct value, such as one per channel:

```python
from dokime_sdk.templates import Repeat


class Reading(Record):
    channel: Field[str] = Field("Channel")
    voltage: Field[float] = Field("Voltage", unit="V")


channels = Section("Channels", cards=[Records()], repeat=Repeat(Reading.channel))
```

`collapsed=True` starts a section folded.

## Add to It During the Run

A step can add a card it could not know in advance:

```python
await ctx.document(Text("Finding", "Ripple doubled above 30 A."), section="output")
```
