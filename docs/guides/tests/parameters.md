# Parameters and Cases

Parameters let one test cover many conditions. Declare them once, and Dokime builds the form, checks the limits and stores
the values with each run.

## Declare Parameters

```python
from dokime_sdk.templates import Parameter, Parameters, TestTemplate, step


class LoadParameters(Parameters):
    serial: Parameter[str] = Parameter("Serial Number")
    load: Parameter[float] = Parameter("Load", unit="A", default=10.0, min=0, max=60)
    mode: Parameter[str] = Parameter("Mode", choices=("fast", "slow"), default="fast")
    channels: Parameter[list[int]] = Parameter("Channels", default=[1, 2], min_items=1, max_items=8)
    comment: Parameter[str | None] = Parameter("Comment", default=None)


class LoadTest(TestTemplate):
    parameters: LoadParameters

    @step("Apply Load")
    async def apply(self, ctx):
        print(self.parameters.load, self.parameters.channels)
```

The annotation gives the type: `bool`, `int`, `float`, `str`, `File` or a list. A parameter without a `default` must be
filled in, unless its type allows `None`. The unit is a word of its own, so leave it out of the label.

## Run One Test Many Times

`sweep` makes one case per value. Sweeps on several parameters are combined:

```python
class CornerParameters(Parameters):
    load: Parameter[float] = Parameter("Load", unit="A", sweep=[10.0, 20.0, 40.0])
    supply: Parameter[float] = Parameter("Supply", unit="V", sweep=[120.0, 230.0])
```

This makes six cases. An operator can type other values in the app, and a script can pass its own:

```python
cases = await client.cases.create(CornerTest, [CornerParameters(load=5.0, supply=230.0)])
```

A list parameter is different: its values go to one case together, for a test that visits them in turn.

## Choose Steps From the Parameters

By default a case runs every step and criterion of its template, in order. When the parameters decide what runs, return a
`Case`:

```python
from dokime_sdk.templates import Case, Field, Record, Step, materialize


class Reading(Record):
    channel: Field[int] = Field("Channel")
    voltage: Field[float] = Field("Voltage", unit="V")


class ChannelParameters(Parameters):
    channels: Parameter[list[int]] = Parameter("Channels", default=[1, 2, 3])


class ChannelTest(TestTemplate):
    parameters: ChannelParameters
    records = (Reading,)

    @materialize
    def steps(self) -> Case:
        return Case(
            steps=[
                Step(f"Channel {channel}", self.measure, identifier=f"channel_{channel}", arguments={"channel": channel})
                for channel in self.parameters.channels
            ]
        )

    @step("Measure")
    async def measure(self, ctx, *, channel: int):
        await ctx.record(Reading(channel=channel, voltage=12.0))
```

Dokime calls this method again when the case runs, so build the steps from the parameters alone, never from the time or a
device.

## Take a File

A `File` parameter shows a file picker. During the run, `path` points to a local copy:

```python
from dokime_sdk.templates import File


class ProfileParameters(Parameters):
    profile: Parameter[File] = Parameter("Load Profile", default=File.asset("assets/profile.csv"), media_types=["text/csv"])
```

`File.asset` names a file shipped with the plugin. Read it in a step with `self.parameters.profile.path.read_text()`.
