# Connect an Instrument

In [Write Your First Test](first-test.md) the hardware was a Python object. Real instruments sit at the end of a cable and speak a
protocol. In this tutorial you connect a power supply over the network, sample it, and find out what happens when somebody pulls
the plug.

You don't need a power supply. You start a small program that answers like one, using SCPI, the text commands most lab
instruments understand. Plan about half an hour.

## Create the Project

```sh
dokime plugin new psu --lang python
cd psu
mise trust
mise install
```

## Start the Simulated Supply

Save this program. It is a supply that ramps up when its output is on:

```python title="src/psu/simulator.py"
import asyncio

state = {"target": 0.0, "on": False, "voltage": 0.0}


def answer(command: str) -> str | None:
    match command.split():
        case ["*IDN?"]:
            return "Example,PSU-1,4711,1.4.2"
        case ["VOLT", value]:
            state["target"] = float(value)
        case ["OUTP", value]:
            state["on"] = value == "ON"
        case ["MEAS:VOLT?"]:
            goal = state["target"] if state["on"] else 0.0
            state["voltage"] += (goal - state["voltage"]) * 0.2
            return f"{state['voltage']:.4f}"


async def serve(reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
    while line := await reader.readline():
        reply = answer(line.decode().strip())
        if reply is not None:
            writer.write(f"{reply}\n".encode())


async def main() -> None:
    server = await asyncio.start_server(serve, "127.0.0.1", 5025)
    print("Power supply at 127.0.0.1:5025")
    await server.serve_forever()


asyncio.run(main())
```

Start it in a second terminal and leave it running:

```sh
uv run python -m psu.simulator
```

## Write the Driver

Your plugin should open the connection once and share it. In Dokime that is a **resource**. Commands go through one method, and a
lock makes sure that a step and an observer never mix up their answers:

```python title="src/psu/supply.py"
import asyncio

from dokime_sdk.operations import Resource, Setting, Settings


class SupplySettings(Settings):
    host: str = Setting.text("Supply Host", default="127.0.0.1")
    port: int = Setting.integer("Supply Port", default=5025, min=1, max=65535)


class Supply(Resource):
    async def open(self, ctx):
        settings = ctx.settings(SupplySettings)
        self.reader, self.writer = await asyncio.open_connection(settings.host, settings.port)
        self.lock = asyncio.Lock()

    async def close(self):
        self.writer.close()

    async def send(self, command: str) -> None:
        async with self.lock:
            self.writer.write(f"{command}\n".encode())
            await self.writer.drain()

    async def query(self, command: str) -> str:
        async with self.lock:
            self.writer.write(f"{command}\n".encode())
            line = await self.reader.readline()
        if not line:
            raise ConnectionError("The power supply closed the connection")
        return line.decode().strip()
```

The address is a **setting**, so that the next bench can use another one without a change to your code.

## Write the Test

The test asks the supply who it is, switches the output on and checks that it reaches 12 V:

```python title="src/psu/startup.py"
from dokime_sdk import Suite, TraceabilityEntry
from dokime_sdk.templates import Check, Document, Field, Observer, Section, Stream, TestTemplate, TimeSeries, criterion, step

from psu.supply import Supply


class Rail(Stream):
    voltage: Field[float] = Field("Output Voltage", unit="V")


class RailObserver(Observer):
    streams = (Rail,)
    interval = 0.1

    async def sample(self, ctx):
        supply = await ctx.resource(Supply)
        return Rail(voltage=float(await supply.query("MEAS:VOLT?")))


plot = TimeSeries("Output", y=[Rail.voltage])
report = Document("Startup", sections=[Section("Output", cards=[plot])])


class StartupTest(TestTemplate):
    observers = (RailObserver,)
    execution_document = report

    @step("Identify")
    async def identify(self, ctx):
        supply = await ctx.resource(Supply)
        maker, model, serial, firmware = (await supply.query("*IDN?")).split(",")
        await ctx.traceability(TraceabilityEntry("Supply", f"{maker} {model}", identifier="supply"))
        await ctx.traceability(TraceabilityEntry("Serial Number", serial, identifier="serial_number"))
        await ctx.traceability(TraceabilityEntry("Firmware", firmware, identifier="firmware"))

    @step("Switch On")
    async def switch_on(self, ctx):
        supply = await ctx.resource(Supply)
        await supply.send("VOLT 12")
        await supply.send("OUTP ON")
        await ctx.sleep(10)

    @criterion("Reaches 12 V")
    async def reaches(self, ctx):
        voltage = await ctx.statistics(Rail.voltage)
        return Check("Final Voltage", voltage.last, min=11.9, max=12.1, unit="V")

    async def cleanup(self, ctx):
        supply = await ctx.resource(Supply)
        await supply.send("OUTP OFF")


class PowerSuite(Suite):
    templates = [StartupTest]
```

Look at `cleanup`. A real supply keeps its output on until someone switches it off, so this belongs into every test that
switches something on.

## Add It to the Plugin

Open `src/psu/plugin/__init__.py`. Import your parts, then add the suite, the settings and the resource to the class that is
already there:

```python title="src/psu/plugin/__init__.py"
from psu.startup import PowerSuite
from psu.supply import Supply, SupplySettings

    suites = [CaptureSuite, PowerSuite]
    settings = (ConnectionSettings, SupplySettings)
    resources = [Supply]
```

## Run It

```sh
dokime plugin dev .
```

In **Library**, choose **Startup Test**, add it to a new cycle and click **Start**. The voltage climbs to 12 V and the test
passes. The traceability of the run shows the supply, its serial number and its firmware, so in a year you still know what you
tested.

## Pull the Plug

Now find out what your test does on a bad day. Start it again. While **Switch On** is running, stop the simulator in the other
terminal with Ctrl+C.

Three things happen:

- The step keeps waiting, because one failed read doesn't end a test. The plot stops where the supply disappeared, and a note
  on the run says why. Dokime stores that time as a gap and never fills in values it didn't measure.
- `cleanup` can't switch the output off, because nobody answers.
- The run therefore ends as **Interrupted**, not as **Passed**, although the last voltage it saw was fine. That is the honest
  answer: nobody knows whether the output is still on.

Often there is no point in waiting once the instrument is gone. Make the observer strict:

```python title="src/psu/startup.py"
class RailObserver(Observer):
    streams = (Rail,)
    interval = 0.1
    strict = True
```

Start the simulator, restart `dokime plugin dev`, and pull the plug again. This time the run ends right away.

## Use Your Own Instrument

Change **Supply Host** under **Settings > Plugins** to your instrument's address, and use its commands in `startup.py`. For an
instrument on USB or GPIB, open it with your usual driver, such as PyVISA, inside `open`. Such drivers block while they wait,
so read
[Keep Slow Calls From Blocking](../guides/plugins/connect-devices.md#keep-slow-calls-from-blocking) first.

## Next

- [Automate a Test](automate.md): run it without the app.
- [Offer Operations](../guides/plugins/operations.md): let scripts and assistants measure a voltage.
- [Judge Results With Criteria](../guides/tests/criteria.md): more ways to decide.
