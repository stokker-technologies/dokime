# Write Your First Test

You will write a thermal soak: heat a part to a target, hold it there, watch its temperature and decide whether it stayed
below its limit. A simulated chamber stands in for the hardware, so you can follow along at your desk.

At the end you will have three cases from one template, a live plot with its limit and a report.

## Create the Project

You need the [desktop app](../getting-started/installation.md) and [mise](https://mise.jdx.dev).

```sh
dokime plugin new thermal --lang python
cd thermal
mise trust
mise install
```

You will add two files next to the ones in `src/thermal/` and change one.

## Add an Instrument

Every bench has a driver. This one pretends: the part follows its target with a delay, and settles a little above it.

```python title="src/thermal/chamber.py"
"""A Simulated Climate Chamber."""

import random


class Chamber:
    def __init__(self) -> None:
        self.target = 23.0
        self._part = 23.0

    def read(self) -> float:
        """The part's temperature, in °C. Each call moves it closer to the target."""
        self._part += (self.target * 1.02 - self._part) * 0.03
        return self._part + random.uniform(-0.2, 0.2)


chamber = Chamber()
```

## Declare What You Measure

Start the test file with a stream, which is a class with one field per sampled value. The label and unit are written once
and appear on every plot, table and report.

```python title="src/thermal/soak.py"
"""Hold a Part at Temperature and Check Its Limit."""

from dokime_sdk import Suite
from dokime_sdk.templates import Check, Document, Field, Observer, Parameter, Parameters, ReferenceLine
from dokime_sdk.templates import Section, Stream, TestTemplate, TimeSeries, criterion, step

from thermal.chamber import chamber

LIMIT = 95.0


class Part(Stream):
    temperature: Field[float] = Field("Part Temperature", unit="°C")


class Thermocouple(Observer):
    streams = (Part,)
    interval = 0.1

    async def sample(self, ctx):
        return Part(temperature=chamber.read())
```

The observer calls `sample` every 0.1 seconds for as long as the test runs. Your steps never have to poll.

## Declare the Parameters

```python title="src/thermal/soak.py (continued)"
class SoakParameters(Parameters):
    target: Parameter[float] = Parameter("Target", unit="°C", sweep=[60.0, 85.0, 105.0])
```

`sweep` turns one template into three cases, one per target.

## Lay Out the Report

A plot names the fields it draws. The document you write here is both the live view and the report.

```python title="src/thermal/soak.py (continued)"
limit = ReferenceLine(LIMIT, label="Limit")
plot = TimeSeries(y=[Part.temperature], reference_lines=[limit])
report = Document("Thermal Soak", sections=[Section("Chamber", cards=[plot])])
```

## Write the Test

```python title="src/thermal/soak.py (continued)"
class ThermalSoak(TestTemplate):
    parameters: SoakParameters
    observers = (Thermocouple,)
    execution_document = report
    cycle_document = report

    @step("Soak")
    async def soak(self, ctx):
        chamber.target = self.parameters.target
        await ctx.sleep(20)

    @step("Inspect")
    async def inspect(self, ctx):
        self.answer = await ctx.prompt("Is the enclosure intact?", choices=["Yes", "No"])

    @criterion("Stays Below Limit")
    async def below_limit(self, ctx):
        temperature = await ctx.statistics(Part.temperature)
        return Check("Highest Temperature", temperature.max, max=LIMIT, unit="°C")

    @criterion("Enclosure Intact")
    async def intact(self, ctx):
        return self.answer == "Yes"

    async def cleanup(self, ctx):
        chamber.target = 23.0


class ClimateSuite(Suite):
    templates = [ThermalSoak]
```

Four things to notice:

- Handlers are `async`. `ctx.sleep` waits on the test's own clock, so Pause and Stop work in the middle of a soak.
- `self` lasts for one execution, so a step can leave a value for a criterion.
- `Check` returns the measured value with its limit. Dokime compares them and shows both.
- `cleanup` always runs, also after a failure or a stop.

## Add It to the Plugin

Open `src/thermal/plugin/__init__.py`, import your suite and add it to `suites`:

```python title="src/thermal/plugin/__init__.py"
from thermal.soak import ClimateSuite

class ExamplePlugin(Plugin):
    identifier = "thermal"
    suites = [CaptureSuite, ClimateSuite]
    # Leave the lines below as they are.
```

Check the declarations without running anything:

```sh
dokime plugin check .
```

## Run It

```sh
dokime plugin dev .
```

The app opens on a temporary host. In **Library**, pick **Thermal Soak** and add it to a new cycle. The cycle has three
cases, one per target. Open the first, click **Start** and answer the question at its end. Then run the other two, one
after the other: they share one chamber.

![A cycle of three thermal soaks: two passed, the third crossing its temperature limit](../screenshots/hero-light.png)

At 60 and 85 °C the test passes. At 105 °C the part crosses the line at 95 °C, and **Stays Below Limit** fails with the
highest temperature beside it.

## Hand It Over

Click **Seal Cycle**, then **Download Report**. Send the file to someone without Dokime: the plots zoom, the steps, answers
and limits are there, and there is nothing to install.

## Next

- [Automate a Test](automate.md): run the same cases from a script.
- [Analyze the Evidence](analyze-evidence.md): load the samples into a data frame.
- [Connect Devices](../guides/plugins/connect-devices.md): replace the simulated chamber with a real one.
