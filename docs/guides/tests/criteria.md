# Judge Results With Criteria

A criterion decides whether one thing about a run is good enough. The test passes when all its criteria pass. They run after
the last step, on the stored data.

The examples judge the stream `Rail` from [Measure With Streams and Records](measurements.md).

## Compare a Value With Its Limits

Return a **check**: a label, the measured value and its limits. Don't compare them yourself. Dokime does it, and shows the
value beside its limit in the app and the report.

```rust
struct LoadTest;

impl LoadTest {
    async fn regulated(ctx: &Context) -> Result<Vec<Check>> {
        let voltage = ctx.statistics(Rail::voltage()).read().await?;
        Ok(vec![
            Check { min: Some(11.88.into()), unit: "V".into(), ..Check::new("Lowest Voltage", voltage.min) },
            Check { max: Some(12.12.into()), unit: "V".into(), ..Check::new("Highest Voltage", voltage.max) },
        ])
    }

    fn template() -> Template {
        Template {
            observers: vec![ObserverType::of::<RailObserver>()],
            criteria: vec![Criterion::new("Output in Regulation", Self::regulated)],
            ..Template::of::<Self>()
        }
    }
}
```

```python
from dokime_sdk.templates import Check, TestTemplate, criterion


class LoadTest(TestTemplate):
    observers = (RailObserver,)

    @criterion("Output in Regulation")
    async def regulated(self, ctx):
        voltage = await ctx.statistics(Rail.voltage)
        return [
            Check("Lowest Voltage", voltage.min, min=11.88, unit="V"),
            Check("Highest Voltage", voltage.max, max=12.12, unit="V"),
        ]
```

```csharp
public sealed class LoadTest : TestTemplate
{
  public override IReadOnlyList<Observer> Observers => [new RailObserver()];

  [Criterion("Output in Regulation")]
  public async Task<Check[]> Regulated(Context context)
  {
    var voltage = await context.StatisticsAsync(Rail.Field(row => row.Voltage));
    return
    [
      new Check("Lowest Voltage", voltage.Min) { Min = 11.88, Unit = "V" },
      new Check("Highest Voltage", voltage.Max) { Max = 12.12, Unit = "V" },
    ];
  }
}
```

```cpp
class LoadTest : public TestTemplate {
public:
  std::vector<Check> regulated(Context &ctx) {
    const auto voltage = ctx.statistics(Rail::field(&Rail::voltage));
    return {{.label = "Lowest Voltage", .value = voltage.min, .min = 11.88, .unit = "V"},
            {.label = "Highest Voltage", .value = voltage.max, .max = 12.12, .unit = "V"}};
  }

  static Template definition() {
    const auto regulated = Criterion::method<&LoadTest::regulated>("Output in Regulation");
    return Template::from<LoadTest>({}, {.criteria = {regulated}, .observers = {Observer::from<RailObserver>()}});
  }
};
```

Limits are inclusive: 11.88 V passes. A criterion with several checks passes when each of them does.

## Compare With an Exact Value

Use an equality check for a text, a whole number or a yes/no value, such as a firmware version:

```rust
Check { equals: Some("1.4.2".into()), ..Check::new("Firmware", firmware) }
```

```python
Check("Firmware", firmware, equals="1.4.2")
```

```csharp
new Check("Firmware", firmware) { EqualTo = "1.4.2" }
```

```cpp
Check{.label = "Firmware", .value = firmware, .equals = "1.4.2"}
```

## Answer Yes or No

Return a boolean when there is no number to show:

```rust
async fn intact(ctx: &Context) -> Result<bool> {
    Ok(ctx.get::<Inspected>()?.answer == "Yes")
}
```

```python
@criterion("Enclosure Intact")
async def intact(self, ctx):
    return self.answer == "Yes"
```

```csharp
[Criterion("Enclosure Intact")]
public Task<bool> Intact(Context context) => Task.FromResult(answer == "Yes");
```

```cpp
bool intact(Context &) {
  return answer == "Yes";
}
```

Prefer a check when you have a value. "55.8 mV, at most 50 mV" tells the reader more than "Failed".

## Stop Early

Some problems make the rest of a test pointless or unsafe. Let the step fail, and the remaining steps are skipped:

```rust
async fn interlock(_: &Context) -> Result<()> {
    if !door_closed() {
        return Err(dokime::Error::Invalid("Close the Chamber Door, Then Run the Test Again".into()));
    }
    Ok(())
}
```

```python
@step("Check Interlock")
async def interlock(self, ctx):
    if not door_closed():
        raise RuntimeError("Close the Chamber Door, Then Run the Test Again")
```

```csharp
[Step("Check Interlock")]
public Task Interlock(Context context) =>
  DoorClosed() ? Task.CompletedTask : throw new InvalidOperationException("Close the Chamber Door, Then Run the Test Again");
```

```cpp
void interlock(Context &) {
  if (!door_closed())
    throw std::runtime_error("Close the Chamber Door, Then Run the Test Again");
}
```

The operator sees your message, so say what to do next.

## Always Clean Up

Turn off supplies and heaters in **cleanup**, not in the last step. Cleanup runs however the test ends: finished, failed or
stopped by the operator.

```rust
async fn cleanup(_: &Context) -> Result<()> {
    output_off();
    Ok(())
}

fn template() -> Template {
    Template { cleanup: Some(Handler::new(cleanup)), ..Template::of::<SafeTest>() }
}
```

```python
class SafeTest(TestTemplate):
    async def cleanup(self, ctx):
        output_off()
```

```csharp
public sealed class SafeTest : TestTemplate
{
  public override Task CleanupAsync(Context context, CancellationToken cancellationToken = default)
  {
    OutputOff();
    return Task.CompletedTask;
  }
}
```

```cpp
class SafeTest : public TestTemplate {
public:
  void cleanup(Context &) {
    output_off();
  }
};
```

## Related

- [How Results Are Decided](../../explanation/results.md): why a run without criteria never passes, and what "Errored" means.
- [Checks](../../reference/test-behavior.md#checks): the exact rules.
