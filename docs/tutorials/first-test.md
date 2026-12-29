# Write Your First Test

In this tutorial you write a thermal test: heat a part, watch its temperature and decide whether it stayed below its limit. A
simulated climate chamber stands in for the hardware, so you can follow along at your desk.

You build the test in five small stages and run it after each one. Plan about half an hour. You need some Python, the
[desktop app](../getting-started/installation.md) and [mise](https://mise.jdx.dev).

## Create the Project

```sh
dokime plugin new thermal --lang python
cd thermal
mise trust
mise install
```

The project already contains a small example, which you can ignore. You will add two files to `src/thermal/`.

The first one is the simulated chamber. The part inside follows the chamber's target slowly, and gets a little hotter than
it should:

```python title="src/thermal/chamber.py"
import random


class Chamber:
    def __init__(self) -> None:
        self.target = 23.0
        self._part = 23.0

    def read(self) -> float:
        """Read the part's temperature in °C. Each call moves it closer to the target."""
        self._part += (self.target * 1.02 - self._part) * 0.03
        return self._part + random.uniform(-0.2, 0.2)


chamber = Chamber()
```

## Stage 1: Run a Step

A test is a class with steps. Yours has one step. It heats the chamber and waits 20 seconds:

```python title="src/thermal/soak.py"
from dokime_sdk import Suite
from dokime_sdk.templates import TestTemplate, step

from thermal.chamber import chamber


class ThermalSoak(TestTemplate):
    @step("Soak")
    async def soak(self, ctx):
        chamber.target = 60.0
        await ctx.sleep(20)


class ClimateSuite(Suite):
    templates = [ThermalSoak]
```

A **suite** is a group of tests. Add yours to the plugin, so that Dokime offers it. Open
`src/thermal/plugin/__init__.py`, import the suite and add it to the `suites` line that is already there:

```python title="src/thermal/plugin/__init__.py"
from thermal.soak import ClimateSuite

    suites = [CaptureSuite, ClimateSuite]
```

Now start it:

```sh
dokime plugin dev .
```

This builds your plugin and opens the app with temporary data, which is deleted when you stop. Then:

1. Open **Library** and choose **Thermal Soak**.
2. In **Add to Cycle**, click **New Cycle**, then **Create and Add**. A cycle is a folder for results that belong together.
3. Open the new entry under **Cycles** and click **Start**.

You see the step run for 20 seconds. The run then ends as **Completed**, not as **Passed**, because you haven't said yet what is
good and what is bad.

## Stage 2: Measure the Temperature

Now watch the part while the step waits. Declare a **stream** for the values and an **observer** that samples them ten times a
second. A plot shows them. Replace the content of `soak.py`:

```python title="src/thermal/soak.py"
from dokime_sdk import Suite
from dokime_sdk.templates import Document, Field, Observer, Section, Stream, TestTemplate, TimeSeries, step

from thermal.chamber import chamber


class Part(Stream):
    temperature: Field[float] = Field("Part Temperature", unit="°C")


class Thermocouple(Observer):
    streams = (Part,)
    interval = 0.1

    async def sample(self, ctx):
        return Part(temperature=chamber.read())


plot = TimeSeries("Temperature", y=[Part.temperature])
report = Document("Thermal Soak", sections=[Section("Chamber", cards=[plot])])


class ThermalSoak(TestTemplate):
    observers = (Thermocouple,)
    execution_document = report
    cycle_document = report

    @step("Soak")
    async def soak(self, ctx):
        chamber.target = 60.0
        await ctx.sleep(20)


class ClimateSuite(Suite):
    templates = [ThermalSoak]
```

The step didn't change. The observer works beside it, for as long as the test runs.

Stop `dokime plugin dev` with Ctrl+C and start it again. Run the test as before. This time you see the temperature climb while
the step waits.

## Stage 3: Judge the Result

The part must stay below 95 °C. Import `Check`, `ReferenceLine` and `criterion`, and draw the limit into the plot:

```python title="src/thermal/soak.py"
from dokime_sdk.templates import Check, ReferenceLine, criterion

LIMIT = 95.0

limit = ReferenceLine(LIMIT, label="Limit")
plot = TimeSeries("Temperature", y=[Part.temperature], reference_lines=[limit])
```

Then add a **criterion** to the class `ThermalSoak`, below the step:

```python title="src/thermal/soak.py"
    @criterion("Stays Below Limit")
    async def below_limit(self, ctx):
        temperature = await ctx.statistics(Part.temperature)
        return Check("Highest Temperature", temperature.max, max=LIMIT, unit="°C")
```

A criterion runs after the last step. You return the measured value and its limit, and Dokime compares them. Run the test again.
It passes, and the result shows the highest temperature beside the limit.

## Stage 4: Try More Temperatures

One temperature proves little. Turn the target into a **parameter** with three values. Import `Parameter` and `Parameters`,
and add this class above `ThermalSoak`:

```python title="src/thermal/soak.py"
from dokime_sdk.templates import Parameter, Parameters


class SoakParameters(Parameters):
    target: Parameter[float] = Parameter("Target", unit="°C", sweep=[60.0, 85.0, 105.0])
```

Tell the test about it with one new line, and use the value in the step:

```python title="src/thermal/soak.py"
class ThermalSoak(TestTemplate):
    parameters: SoakParameters

    @step("Soak")
    async def soak(self, ctx):
        chamber.target = self.parameters.target
        await ctx.sleep(20)
```

Keep the other lines of the class. Restart, and add **Thermal Soak** to a new cycle. The cycle now has three entries, one for each target. Start them one after the
other, because they share one chamber.

![A cycle of three thermal soaks: two passed, the third crossing its temperature limit](../screenshots/hero-light.png)

At 60 and 85 °C the test passes. At 105 °C the part crosses the line, and the test fails. You didn't copy any code to get
there.

## Stage 5: Ask the Operator, and Clean Up

Some things only a person can see. Add a second step that asks a question, and a criterion that uses the answer. The method
`cleanup` cools the chamber down again. It runs at the end of every test, even a failed or stopped one:

```python title="src/thermal/soak.py"
    @step("Inspect")
    async def inspect(self, ctx):
        self.answer = await ctx.prompt("Is the enclosure intact?", choices=["Yes", "No"])

    @criterion("Enclosure Intact")
    async def intact(self, ctx):
        return self.answer == "Yes"

    async def cleanup(self, ctx):
        chamber.target = 23.0
```

Run it once more. After the soak, the test waits for your answer.

## Send the Report

Open the cycle, click **Seal Cycle** and then **Download Report**. Sealing closes the results, so nobody can change them
afterwards. The report is one file that opens in any browser. The plots still zoom in it, and whoever gets it needs nothing
installed.

## The Whole File

<details>
<summary>src/thermal/soak.py</summary>

```python title="src/thermal/soak.py"
from dokime_sdk import Suite
from dokime_sdk.templates import (
    Check,
    Document,
    Field,
    Observer,
    Parameter,
    Parameters,
    ReferenceLine,
    Section,
    Stream,
    TestTemplate,
    TimeSeries,
    criterion,
    step,
)

from thermal.chamber import chamber

LIMIT = 95.0


class Part(Stream):
    temperature: Field[float] = Field("Part Temperature", unit="°C")


class Thermocouple(Observer):
    streams = (Part,)
    interval = 0.1

    async def sample(self, ctx):
        return Part(temperature=chamber.read())


class SoakParameters(Parameters):
    target: Parameter[float] = Parameter("Target", unit="°C", sweep=[60.0, 85.0, 105.0])


limit = ReferenceLine(LIMIT, label="Limit")
plot = TimeSeries("Temperature", y=[Part.temperature], reference_lines=[limit])
report = Document("Thermal Soak", sections=[Section("Chamber", cards=[plot])])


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

</details>

## What You Built

You wrote a test that measures in the background, tries three conditions, asks a person and decides for itself. Next:

- [Connect an Instrument](instrument.md): read a real protocol instead of a Python object.
- [Automate a Test](automate.md): run the same test without the app.
- [How Dokime Works](../explanation/how-dokime-works.md): the ideas behind what you just did.
