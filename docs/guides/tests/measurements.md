# Measure With Streams and Records

A test stores two kinds of data:

- A **stream** holds values sampled over time, such as a voltage read twenty times a second.
- A **record** is one row for something that happened, such as a protection trip or a finished load point.

If you would draw it as a line, it's a stream. If you would write it as a row in a table, it's a record.

## Declare Your Data

Write one class or struct per stream or record. Each field states its label and unit once, and every plot, table and report
takes them from there.

```rust
#[derive(dokime::Stream)]
#[dokime(package = "bench")]
struct Rail {
    #[dokime(label = "Output Voltage", unit = "V")]
    voltage: f64,
    #[dokime(label = "Load Current", unit = "A")]
    current: f64,
}

#[derive(dokime::Record)]
#[dokime(package = "bench")]
struct LoadPoint {
    #[dokime(label = "Load", unit = "A")]
    load: f64,
}
```

```python
from dokime_sdk.templates import Field, Record, Stream


class Rail(Stream):
    voltage: Field[float] = Field("Output Voltage", unit="V")
    current: Field[float] = Field("Load Current", unit="A")


class LoadPoint(Record):
    load: Field[float] = Field("Load", unit="A")
```

```csharp
public sealed class Rail : Dokime.Templates.Stream<Rail>
{
  [Field("Output Voltage", Unit = "V")]
  public double Voltage { get; init; }

  [Field("Load Current", Unit = "A")]
  public double Current { get; init; }
}

public sealed class LoadPoint : Record<LoadPoint>
{
  [Field("Load", Unit = "A")]
  public double Load { get; init; }
}
```

```cpp
struct Rail : Stream<Rail> {
  double voltage = 0;
  double current = 0;

  static Row definition() {
    return {.label = "Rail",
            .fields = {Field::of<&Rail::voltage>("Output Voltage", {.unit = "V"}),
                       Field::of<&Rail::current>("Load Current", {.unit = "A"})}};
  }
};

struct LoadPoint : Record<LoadPoint> {
  double load = 0;

  static Row definition() {
    return {.label = "Load Point", .fields = {Field::of<&LoadPoint::load>("Load", {.unit = "A"})}};
  }
};
```

## Sample an Instrument

An **observer** reads an instrument at a fixed interval, in the background, for as long as the test runs. Your steps never
have to poll. This one samples every 50 ms:

```rust
#[derive(Default)]
struct RailObserver;

impl Schedule for RailObserver {
    const INTERVAL: Duration = Duration::from_millis(50);
}

impl Observer for RailObserver {
    type Streams = Rail;

    async fn sample(&mut self, _: &operations::Context) -> Result<Rail> {
        Ok(Rail { voltage: 12.01, current: 1.5 }) // Read your instrument here.
    }
}
```

```python
from dokime_sdk.templates import Observer


class RailObserver(Observer):
    streams = (Rail,)
    interval = 0.05

    async def sample(self, ctx):
        return Rail(voltage=12.01, current=1.5)  # Read your instrument here.
```

```csharp
public sealed class RailObserver : Observer<Rail>
{
  public override TimeSpan Interval => TimeSpan.FromMilliseconds(50);

  public override Task<Rail> SampleAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default) =>
    Task.FromResult(new Rail { Voltage = 12.01, Current = 1.5 }); // Read your instrument here.
}
```

```cpp
class RailObserver {
public:
  Rail sample(dokime::operations::Context &) {
    return {.voltage = 12.01, .current = 1.5}; // Read your instrument here.
  }
};
```

List the observer on the test. Its stream comes with it. Here the only step waits while the observer samples:

```rust
struct HoldTest;

impl HoldTest {
    async fn hold(ctx: &Context) -> Result<()> {
        ctx.sleep(Duration::from_secs(5)).await
    }

    fn template() -> Template {
        Template {
            observers: vec![ObserverType::of::<RailObserver>()],
            steps: vec![Step::new("Hold", Self::hold)],
            ..Template::of::<Self>()
        }
    }
}
```

```python
class HoldTest(TestTemplate):
    observers = (RailObserver,)

    @step("Hold")
    async def hold(self, ctx):
        await ctx.sleep(5)
```

```csharp
public sealed class HoldTest : TestTemplate
{
  public override IReadOnlyList<Observer> Observers => [new RailObserver()];

  [Step("Hold")]
  public async Task Hold(Context context) => await context.SleepAsync(TimeSpan.FromSeconds(5));
}
```

```cpp
class HoldTest : public TestTemplate {
public:
  void hold(Context &ctx) {
    ctx.sleep(std::chrono::seconds(5));
  }

  static Template definition() {
    const auto rail = Observer::from<RailObserver>({.interval = std::chrono::milliseconds(50)});
    return Template::from<HoldTest>({}, {.steps = {Step::method<&HoldTest::hold>("Hold")}, .observers = {rail}});
  }
};
```

### When a Read Fails

If a read fails, the stream keeps a gap for that moment, the run gets a note, and sampling goes on. Set the observer to
**strict** if a missing sample should end the run instead.

:::caution[Python]
A blocking driver call stops everything else in your plugin, other observers included. Run it in a thread, as shown in
[Connect a Device](../plugins/connect-devices.md#keep-slow-calls-from-blocking).
:::

## Fill Several Streams From One Read

Some instruments return everything at once. Return one row per stream, and they share a timestamp:

```rust
#[derive(dokime::Stream)]
#[dokime(package = "bench")]
struct Heatsink {
    #[dokime(label = "Heatsink Temperature", unit = "°C")]
    temperature: f64,
}

#[derive(Default)]
struct SupplyObserver;

impl Schedule for SupplyObserver {}

impl Observer for SupplyObserver {
    type Streams = (Rail, Heatsink);

    async fn sample(&mut self, _: &operations::Context) -> Result<(Rail, Heatsink)> {
        Ok((Rail { voltage: 12.0, current: 1.5 }, Heatsink { temperature: 41.0 }))
    }
}
```

```python
class Heatsink(Stream):
    temperature: Field[float] = Field("Heatsink Temperature", unit="°C")


class SupplyObserver(Observer):
    streams = (Rail, Heatsink)

    async def sample(self, ctx):
        return Rail(voltage=12.0, current=1.5), Heatsink(temperature=41.0)
```

```csharp
public sealed class Heatsink : Dokime.Templates.Stream<Heatsink>
{
  [Field("Heatsink Temperature", Unit = "°C")]
  public double Temperature { get; init; }
}

public sealed class SupplyObserver : Observer<(Rail, Heatsink)>
{
  public override Task<(Rail, Heatsink)> SampleAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default) =>
    Task.FromResult((new Rail { Voltage = 12.0, Current = 1.5 }, new Heatsink { Temperature = 41.0 }));
}
```

```cpp
struct Heatsink : Stream<Heatsink> {
  double temperature = 0;

  static Row definition() {
    return {.label = "Heatsink", .fields = {Field::of<&Heatsink::temperature>("Heatsink Temperature", {.unit = "°C"})}};
  }
};

class SupplyObserver {
public:
  std::tuple<Rail, Heatsink> sample(dokime::operations::Context &) {
    return {Rail{.voltage = 12.0, .current = 1.5}, Heatsink{.temperature = 41.0}};
  }
};
```

Without an interval, an observer samples once a second.

## Write a Record

List the record on the test, then write a row whenever something happens:

```rust
struct SweepTest;

impl SweepTest {
    async fn sweep(ctx: &Context) -> Result<()> {
        for load in [1.0, 2.0, 5.0] {
            ctx.sleep(Duration::from_secs(1)).await?;
            ctx.record(LoadPoint { load }).await?;
        }
        Ok(())
    }

    fn template() -> Template {
        Template {
            records: vec![LoadPoint::record().into()],
            steps: vec![Step::new("Sweep", Self::sweep)],
            ..Template::of::<Self>()
        }
    }
}
```

```python
class SweepTest(TestTemplate):
    records = (LoadPoint,)

    @step("Sweep")
    async def sweep(self, ctx):
        for load in (1.0, 2.0, 5.0):
            await ctx.sleep(1)
            await ctx.record(LoadPoint(load=load))
```

```csharp
public sealed class SweepTest : TestTemplate
{
  public override IReadOnlyList<RecordType> Records => [typeof(LoadPoint)];

  [Step("Sweep")]
  public async Task Sweep(Context context)
  {
    foreach (var load in new[] { 1.0, 2.0, 5.0 })
    {
      await context.SleepAsync(TimeSpan.FromSeconds(1));
      await context.RecordAsync(new LoadPoint { Load = load });
    }
  }
}
```

```cpp
class SweepTest : public TestTemplate {
public:
  void sweep(Context &ctx) {
    for (const auto load : {1.0, 2.0, 5.0}) {
      ctx.sleep(std::chrono::seconds(1));
      ctx.record(LoadPoint{.load = load});
    }
  }

  static Template definition() {
    return Template::from<SweepTest>({}, {.steps = {Step::method<&SweepTest::sweep>("Sweep")}, .records = {LoadPoint::record()}});
  }
};
```

Observers can write records too, for example when they see a fault. List the record on the observer then.

## Store a Whole Waveform

An oscilloscope hands you thousands of samples in one read. List the stream on the test instead of an observer, and write
the samples from a step together with the time between two of them:

```rust
#[derive(dokime::Stream)]
#[dokime(package = "bench")]
struct Waveform {
    #[dokime(label = "Voltage", unit = "V")]
    voltage: f64,
}

struct CaptureTest;

impl CaptureTest {
    async fn capture(ctx: &Context) -> Result<()> {
        let rows = [0.0, 0.4, 1.0, 0.4, 0.0].map(|voltage| Waveform { voltage });
        let times = SampleTimes { interval: Duration::from_micros(1), ..SampleTimes::default() };
        ctx.sample(Waveform::stream(), &rows, times).await
    }

    fn template() -> Template {
        Template {
            streams: vec![Waveform::stream().into()],
            steps: vec![Step::new("Capture", Self::capture)],
            ..Template::of::<Self>()
        }
    }
}
```

```python
class Waveform(Stream):
    voltage: Field[float] = Field("Voltage", unit="V")


class CaptureTest(TestTemplate):
    streams = (Waveform,)

    @step("Capture")
    async def capture(self, ctx):
        volts = [0.0, 0.4, 1.0, 0.4, 0.0]
        await ctx.sample(Waveform, {"voltage": volts}, interval=1e-6)
```

```csharp
public sealed class Waveform : Dokime.Templates.Stream<Waveform>
{
  [Field("Voltage", Unit = "V")]
  public double Voltage { get; init; }
}

public sealed class CaptureTest : TestTemplate
{
  public override IReadOnlyList<StreamSource> Streams => [typeof(Waveform)];

  [Step("Capture")]
  public async Task Capture(Context context)
  {
    Waveform[] rows = [.. new[] { 0.0, 0.4, 1.0, 0.4, 0.0 }.Select(volts => new Waveform { Voltage = volts })];
    await context.SampleAsync(rows, interval: TimeSpan.FromMicroseconds(1));
  }
}
```

```cpp
struct Waveform : Stream<Waveform> {
  double voltage = 0;

  static Row definition() {
    return {.label = "Waveform", .fields = {Field::of<&Waveform::voltage>("Voltage", {.unit = "V"})}};
  }
};

class CaptureTest : public TestTemplate {
public:
  void capture(Context &ctx) {
    std::vector<Waveform> rows;
    for (const auto volts : {0.0, 0.4, 1.0, 0.4, 0.0})
      rows.push_back({.voltage = volts});
    ctx.sample(rows, {.interval = std::chrono::microseconds(1)});
  }

  static Template definition() {
    return Template::from<CaptureTest>(
        {}, {.steps = {Step::method<&CaptureTest::capture>("Capture")}, .streams = {Waveform::stream()}});
  }
};
```

The last sample is stored at the current time. Pass a start time if the instrument knows better.

## Give Channels Their Own Stream

Four identical channels don't need four classes. Name the same stream several times:

```rust
let channels = (1..=4).map(|number| Rail::named(format!("Channel {number}"), format!("channel_{number}")));
```

```python
CHANNELS = [Rail.named(f"Channel {number}", identifier=f"channel_{number}") for number in range(1, 5)]
```

```csharp
var channels = Enumerable.Range(1, 4).Select(number => Rail.Named($"Channel {number}", $"channel_{number}"));
```

```cpp
std::vector<StreamType<Rail>> channels;
for (const auto number : {1, 2, 3, 4})
  channels.push_back(Rail::named("Channel " + std::to_string(number), "channel_" + std::to_string(number)));
```

## Use What You Measured

A step or a criterion can ask for a summary of everything sampled so far, or read records back:

```rust
let voltage = ctx.statistics(Rail::voltage()).read().await?;
println!("{} to {}, mean {}", voltage.min, voltage.max, voltage.mean);

let last = ctx.records(LoadPoint::record()).last().await?;
```

```python
voltage = await ctx.statistics(Rail.voltage)
print(voltage.min, voltage.max, voltage.mean, voltage.p95)

last = await ctx.records(LoadPoint).last()
```

```csharp
var voltage = await context.StatisticsAsync(Rail.Field(row => row.Voltage));
Console.WriteLine($"{voltage.Min} to {voltage.Max}, mean {voltage.Mean}");

var last = await context.Records<LoadPoint>().LastAsync();
```

```cpp
const auto voltage = ctx.statistics(Rail::field(&Rail::voltage));
std::cout << voltage.min << " to " << voltage.max << ", mean " << voltage.mean << '\n';

const auto last = ctx.records<LoadPoint>().last();
```

Name a step to look only at what it produced. This is how you judge a hold phase without the ramp before it:

```rust
let held = ctx.statistics(Rail::voltage()).step("hold").read().await?;
```

```python
held = await ctx.statistics(Rail.voltage, step="hold")
```

```csharp
var held = await context.StatisticsAsync(Rail.Field(row => row.Voltage), step: "hold");
```

```cpp
const auto held = ctx.statistics(Rail::field(&Rail::voltage), "hold");
```

The name is the step's [identifier](../../explanation/names.md), here from a step function called `hold`. Samples taken between two
steps belong to neither.

## Related

- [Judge Results With Criteria](criteria.md): turn these numbers into pass or fail.
- [Draw Plots](plots.md): show them.
- [Test Behavior](../../reference/test-behavior.md): the exact rules for timing, gaps and field types.
