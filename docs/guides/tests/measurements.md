# Streams and Records

A test produces two kinds of data. A **stream** holds values sampled over time, such as a voltage. A **record** is a row
for something that happened, such as a finished load point.

## Declare Them

```python
from dokime_sdk.templates import Field, Record, Stream


class Rail(Stream):
    voltage: Field[float] = Field("Output Voltage", unit="V")
    current: Field[float] = Field("Load Current", unit="A")


class LoadPoint(Record):
    load: Field[float] = Field("Load", unit="A")
    note: Field[str | None] = Field("Note", default=None)
```

Labels and units are written here once. Plots, tables and reports read them.

| A field holds | Written as |
| --- | --- |
| Numbers | `float`, `int`, or `UInt64` past the range of a signed 64-bit integer |
| Yes or no, text, bytes | `bool`, `str`, `bytes` |
| One of a few values | A text `Enum`, a whole-number `Enum` with a member for zero, or `Literal["idle", "charging"]` |
| Times | `datetime` with a time zone, `date`, `timedelta` |
| Several values | `list[T]`, `dict[str, T]`, or a `Model` with fields of its own |
| Possibly nothing | `T \| None` |

## Sample a Stream

An **observer** samples in the background for as long as the test runs. List it on the template, and its streams come with
it:

```python
from dokime_sdk.templates import Observer, TestTemplate, step


class RailObserver(Observer):
    streams = (Rail,)
    interval = 0.05

    async def sample(self, ctx):
        return Rail(voltage=12.01, current=1.5)


class LoadTest(TestTemplate):
    observers = (RailObserver,)

    @step("Hold")
    async def hold(self, ctx):
        await ctx.sleep(5)
```

`interval` is in seconds. `sample` is async, so run a blocking driver call in a thread:

```python
    async def sample(self, ctx):
        reading = await asyncio.to_thread(supply.read)
        return Rail(voltage=reading.voltage, current=reading.current)
```

**Several streams from one read.** List them all in `streams` and return their rows together, as in
`return Rail(...), Heatsink(...)`. A tick may leave one out.

**When a read fails**, the stream keeps a gap, the run gets a note and sampling goes on. Set `strict = True` on the observer
to end the run instead.

## Write a Record

List the record on the template, then write a row whenever something happens:

```python
class LoadSweep(TestTemplate):
    observers = (RailObserver,)
    records = (LoadPoint,)

    @step("Sweep")
    async def sweep(self, ctx):
        for load in (1.0, 2.0, 5.0):
            await ctx.sleep(1)
            await ctx.record(LoadPoint(load=load))
```

An observer can write records too. List them in its own `records`.

## Write Many Samples at Once

An oscilloscope returns a whole waveform. List its stream in `streams` and write the rows from a step:

```python
class Waveform(Stream):
    voltage: Field[float] = Field("Voltage", unit="V")


class Capture(TestTemplate):
    streams = (Waveform,)

    @step("Capture Waveform")
    async def capture(self, ctx):
        volts = [0.0, 0.4, 1.0, 0.4, 0.0]
        await ctx.sample(Waveform, {"voltage": volts}, interval=1e-6)
```

`interval` is the time between samples. The last one lands now, unless you pass `start`.

## Several Channels

`named` declares the same fields as another stream, for the channels of one instrument:

```python
CHANNELS = [Rail.named(f"Channel {number}", identifier=f"channel_{number}") for number in range(1, 5)]
```

## Read Data Back

A step or a criterion can read what the run has stored so far:

```python
voltage = await ctx.statistics(Rail.voltage, step=self.hold)
print(voltage.min, voltage.max, voltage.mean, voltage.p95)

last = await ctx.records(LoadPoint).last()
count = await ctx.samples(Rail).count()
```

`step=` keeps only what one step produced. Samples taken between two steps belong to neither.
