# Offer Operations

An **operation** is a function that other programs can call through Dokime, such as "measure channel 1". A script, an
[assistant](../app/assistants.md) or another plugin can then use your device without knowing how to talk to it.

## Declare One

Take a request, return a reply:

```rust
use dokime::Visibility;
use dokime::operations::{Context, Operation};

#[derive(dokime::Message)]
#[dokime(package = "bench")]
struct Measure {
    channel: i64,
}

#[derive(dokime::Message)]
#[dokime(package = "bench")]
struct Voltage {
    volts: f64,
}

async fn measure(_: &Context, request: Measure) -> Result<Voltage> {
    Ok(Voltage { volts: 12.0 + request.channel as f64 }) // Read your instrument here.
}

fn plugin() -> Plugin {
    let measure = Operation { description: "Measure one channel".into(), ..Operation::new("supply.measure", Visibility::Public, measure) };
    Plugin { operations: vec![measure], ..Plugin::of::<BenchPlugin>("1.0.0") }
}
```

```python
from dokime_sdk.operations import Model, Request, operation


class Voltage(Model):
    volts: float


class Measure(Request[Voltage]):
    channel: int


@operation("supply.measure", description="Measure one channel")
async def measure(ctx, request: Measure) -> Voltage:
    return Voltage(volts=12.0 + request.channel)  # Read your instrument here.


class BenchPlugin(Plugin):
    operations = [measure]
```

```csharp
public sealed class BenchPlugin : Dokime.Plugin
{
  public override IReadOnlyList<Delegate> Operations => [Measure];

  [Operation("supply.measure")]
  public static Task<double> Measure(Context context, long channel) =>
    Task.FromResult(12.0 + channel); // Read your instrument here.
}
```

```cpp
double measure(dokime::operations::Context &, std::int64_t channel) {
  return 12.0 + channel; // Read your instrument here.
}

const dokime::operations::OperationValue<std::int64_t, double> measure_operation{.identifier = "supply.measure",
                                                                                 .handler = measure};

class BenchPlugin : public dokime::Plugin {
public:
  BenchPlugin() : dokime::Plugin(dokime::Plugin::from<BenchPlugin>("1.0.0", {.operations = {measure_operation}})) {}
};
```

Python and Rust describe the request and the reply with a class or struct. In C# and C++ they are one plain value, or a generated
Protobuf message when you need several.

## Call It

From a terminal, by its full name. This is a good way to try a new operation:

```sh
dokime --remote lab.pair operation call bench.supply.measure --json '{"channel": 1}'
```

From a step or another plugin:

```rust
let reply = ctx.operation(dokime::untyped("bench.supply.measure", serde_json::json!({ "channel": 1 }))).await?;
```

```python
reply = await ctx.operation("bench.supply.measure", {"channel": 1})
```

```csharp
var reply = await context.Operation("bench.supply.measure", new { channel = 1 });
```

```cpp
const auto reply = ctx.operation("bench.supply.measure", dokime::json(R"({"channel": 1})"));
```

A plain value is called `value`, so the C# and C++ examples above take `{"value": 1}`.

## Decide Who May Call It

An operation is public unless you say otherwise:

| Visibility | Who can call it |
| --- | --- |
| Public | Scripts, assistants and other plugins |
| Protected | Other plugins |
| Private | Only this plugin |

An assistant can call every public operation. Think twice before you make "Set voltage to 400 V" public.

## Take Turns on a Device

By default, several calls can run at the same time. If your instrument handles only one, put its operations on a serial
**lane**, and they queue:

```rust
fn plugin() -> Plugin {
    let instrument = Lane::serial("instrument");
    let measure = Operation { lane: Some(instrument.clone()), ..Operation::new("supply.measure", Visibility::Public, measure) };
    Plugin { lanes: vec![instrument], operations: vec![measure], ..Plugin::of::<BenchPlugin>("1.0.0") }
}
```

```python
from dokime_sdk import Lane

instrument = Lane("instrument", serial=True)


@operation("supply.measure", lane=instrument)
async def measure(ctx, request: Measure) -> Voltage:
    return Voltage(volts=12.0 + request.channel)


class BenchPlugin(Plugin):
    lanes = [instrument]
    operations = [measure]
```

```csharp
public sealed class BenchPlugin : Dokime.Plugin
{
  public override IReadOnlyList<Lane> Lanes => [Lane.Serial("instrument")];
  public override IReadOnlyList<Delegate> Operations => [Measure];

  [Operation("supply.measure", Lane = "instrument")]
  public static Task<double> Measure(Context context, long channel) => Task.FromResult(12.0 + channel);
}
```

```cpp
const auto instrument = dokime::Lane::serial("instrument");
const dokime::operations::OperationValue<std::int64_t, double> measure_operation{
    .identifier = "supply.measure", .handler = measure, .lane = instrument};

class BenchPlugin : public dokime::Plugin {
public:
  BenchPlugin()
      : dokime::Plugin(dokime::Plugin::from<BenchPlugin>("1.0.0", {.lanes = {instrument}, .operations = {measure_operation}})) {}
};
```

## Retry After a Glitch

A cable glitch shouldn't end an eight-hour test. A **policy** says how long an operation may take and how often Dokime tries it:

```rust
fn measure_operation() -> Operation {
    let retries = RetryPolicy { total_attempts: 3, initial: Duration::from_millis(500), ..Default::default() };
    let policy = OperationPolicy { timeout: Some(Duration::from_secs(60)), retries: Some(retries), ..Default::default() };
    Operation { replay_safe: true, policy: Some(policy), ..Operation::new("supply.measure", Visibility::Public, measure) }
}
```

```python
from dokime_sdk.operations import OperationPolicy, RetryPolicy

patient = OperationPolicy(timeout=60, retries=RetryPolicy(total_attempts=3, initial=0.5))


@operation("supply.measure", policy=patient, replay_safe=True)
async def measure(ctx, request: Measure) -> Voltage:
    return Voltage(volts=12.0 + request.channel)
```

```csharp
public static class Supply
{
  public static readonly OperationPolicy Patient =
    new(Timeout: TimeSpan.FromMinutes(1), Retries: new RetryPolicy(3, TimeSpan.FromMilliseconds(500)));

  [Operation("supply.measure", Policy = nameof(Patient), ReplaySafe = true)]
  public static Task<double> Measure(Context context, long channel) => Task.FromResult(12.0 + channel);
}
```

```cpp
const dokime::operations::OperationPolicy patient{
    .timeout = std::chrono::minutes(1),
    .retries = dokime::operations::RetryPolicy{.total_attempts = 3, .initial = std::chrono::milliseconds(500)}};
const dokime::operations::OperationValue<std::int64_t, double> measure_operation{
    .identifier = "supply.measure", .handler = measure, .policy = patient, .replay_safe = true};
```

**Replay safe** is your promise that running the operation twice does no harm. Reading a voltage is safe. Pressing a start button isn't.
Without the promise Dokime never repeats it.

Only failures that may pass are tried again. Dokime can't tell a loose cable from a wrong command, so translate your driver's
exceptions in one place, on the plugin:

```rust
fn explain(error: &(dyn std::error::Error + 'static)) -> Option<dokime::Error> {
    let io = error.downcast_ref::<std::io::Error>()?;
    Some(dokime::Error::failure(Classification::Transient, "supply_lost", io.to_string(), "Reconnect the Supply"))
}

fn plugin() -> Plugin {
    Plugin { failure: Some(Arc::new(explain)), ..Plugin::of::<BenchPlugin>("1.0.0") }
}
```

```python
from dokime_sdk.operations import OperationError


def explain(error: Exception) -> OperationError | None:
    if isinstance(error, ConnectionError):
        return OperationError("transient", message=str(error), action="Reconnect the Supply")
    return None


class BenchPlugin(Plugin):
    failure = explain
```

```csharp
public sealed class BenchPlugin : Dokime.Plugin
{
  public override Func<Exception, OperationException?> Failure => error => error is IOException
    ? new OperationException(new Failure
      {
        Classification = Classification.Transient, Message = error.Message, Action = "Reconnect the Supply",
      })
    : null;
}
```

```cpp
std::optional<harmos::OperationError> explain(std::exception_ptr error) {
  try {
    std::rethrow_exception(error);
  } catch (const std::ios_base::failure &lost) {
    harmos::model::Failure failure;
    failure.set_classification(harmos::CLASSIFICATION_TRANSIENT);
    failure.set_message(lost.what());
    failure.set_action("Reconnect the Supply");
    return harmos::OperationError(failure);
  } catch (...) {
    return std::nullopt;
  }
}

class BenchPlugin : public dokime::Plugin {
public:
  BenchPlugin() : dokime::Plugin(dokime::Plugin::from<BenchPlugin>("1.0.0", {.failure = explain})) {}
};
```

The operator sees the message and the action, so the action should say what to do. Every other exception ends the call at
once.
