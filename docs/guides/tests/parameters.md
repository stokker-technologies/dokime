# Add Parameters

Use parameters when one test should cover several conditions: three load currents, two firmware versions, any serial number.
You declare each value once. Dokime builds the form in the app, refuses values outside the limits and stores the values
with every run.

## Declare a Parameter

Give each parameter a label. Add a unit, a default and limits where they help the operator:

```rust
#[derive(dokime::Parameters)]
struct LoadParameters {
    #[dokime(label = "Serial Number")]
    serial: String,
    #[dokime(label = "Load", unit = "A", default = 10.0, min = 0.0, max = 60.0)]
    load: f64,
    #[dokime(label = "Comment")]
    comment: Option<String>,
}
```

```python
from dokime_sdk.templates import Parameter, Parameters


class LoadParameters(Parameters):
    serial: Parameter[str] = Parameter("Serial Number")
    load: Parameter[float] = Parameter("Load", unit="A", default=10.0, min=0, max=60)
    comment: Parameter[str | None] = Parameter("Comment", default=None)
```

```csharp
public sealed class LoadParameters : Parameters
{
  [Parameter("Serial Number")]
  public required string Serial { get; init; }

  [Parameter("Load", Unit = "A", Min = 0.0, Max = 60.0)]
  public double Load { get; init; } = 10.0;

  [Parameter("Comment")]
  public string? Comment { get; init; }
}
```

```cpp
struct LoadParameters {
  std::string serial;
  double load = 10.0;
  std::optional<std::string> comment;

  static std::vector<Parameter> definition() {
    return {Parameter::of<&LoadParameters::serial>("Serial Number", {.required = true}),
            Parameter::of<&LoadParameters::load>("Load", {.unit = "A", .min = 0.0, .max = 60.0}),
            Parameter::of<&LoadParameters::comment>("Comment")};
  }
};
```

The operator must fill in the serial number, because it has no default. The load starts at 10 A. The comment may stay empty.

Write the unit in its own place, not in the label. Dokime shows it next to the value everywhere.

## Read It in the Test

Connect the parameters to the template, then read them in any step or criterion:

```rust
struct LoadTest;

impl LoadTest {
    async fn apply(ctx: &Context) -> Result<()> {
        let parameters = ctx.parameters::<LoadParameters>()?;
        ctx.note(format!("Applying {} A", parameters.load)).await?;
        Ok(())
    }

    fn template() -> Template {
        Template {
            parameters: TemplateParameters::of::<LoadParameters>(),
            steps: vec![Step::new("Apply Load", Self::apply)],
            ..Template::of::<Self>()
        }
    }
}
```

```python
class LoadTest(TestTemplate):
    parameters: LoadParameters

    @step("Apply Load")
    async def apply(self, ctx):
        await ctx.note(f"Applying {self.parameters.load} A")
```

```csharp
public sealed class LoadTest : TestTemplate<LoadParameters>
{
  [Step("Apply Load")]
  public async Task Apply(Context context)
  {
    await context.NoteAsync($"Applying {Parameters.Load} A");
  }
}
```

```cpp
class LoadTest : public TestTemplate {
public:
  LoadParameters parameters;

  void apply(Context &ctx) {
    ctx.note("Applying " + std::to_string(parameters.load) + " A");
  }

  static Template definition() {
    return Template::from<LoadTest>({}, {.steps = {Step::method<&LoadTest::apply>("Apply Load")}});
  }
};
```

## Run It Once per Value

Replace the default with a **sweep** to run the test once for each value. Two sweeps are combined, so the template below
makes six [cases](../../explanation/how-dokime-works.md#from-test-to-result): each of three loads at each of two supply
voltages.

```rust
#[derive(dokime::Parameters)]
struct CornerParameters {
    #[dokime(label = "Load", unit = "A", sweep = [10.0, 20.0, 40.0])]
    load: f64,
    #[dokime(label = "Supply", unit = "V", sweep = [120.0, 230.0])]
    supply: f64,
}
```

```python
class CornerParameters(Parameters):
    load: Parameter[float] = Parameter("Load", unit="A", sweep=[10.0, 20.0, 40.0])
    supply: Parameter[float] = Parameter("Supply", unit="V", sweep=[120.0, 230.0])
```

```csharp
public sealed class CornerParameters : Parameters
{
  [Parameter("Load", Unit = "A", Sweep = new[] { 10.0, 20.0, 40.0 })]
  public double Load { get; init; }

  [Parameter("Supply", Unit = "V", Sweep = new[] { 120.0, 230.0 })]
  public double Supply { get; init; }
}
```

```cpp
struct CornerParameters {
  double load = 10.0;
  double supply = 120.0;

  static std::vector<Parameter> definition() {
    return {Parameter::of<&CornerParameters::load>("Load", {.unit = "A", .sweep = {10.0, 20.0, 40.0}}),
            Parameter::of<&CornerParameters::supply>("Supply", {.unit = "V", .sweep = {120.0, 230.0}})};
  }
};
```

A sweep is only a suggestion. The operator can type other values in the app, and a [script](../automation/scripts.md) can
pass its own.

:::note
A list parameter is something else. Its values go to **one** case together, for a test that visits them one after the other.
:::

## Offer a Choice or a List

Limit a value to a few options with `choices`, and accept several values with a list type:

```rust
#[derive(dokime::Parameters)]
struct ScanParameters {
    #[dokime(label = "Mode", choices = ["fast", "slow"], default = "fast")]
    mode: String,
    #[dokime(label = "Channels", default = [1, 2], min_items = 1, max_items = 8)]
    channels: Vec<i64>,
}
```

```python
class ScanParameters(Parameters):
    mode: Parameter[str] = Parameter("Mode", choices=("fast", "slow"), default="fast")
    channels: Parameter[list[int]] = Parameter("Channels", default=[1, 2], min_items=1, max_items=8)
```

```csharp
public sealed class ScanParameters : Parameters
{
  [Parameter("Mode", Choices = new[] { "fast", "slow" })]
  public string Mode { get; init; } = "fast";

  [Parameter("Channels", MinItems = 1, MaxItems = 8)]
  public IReadOnlyList<long> Channels { get; init; } = [1, 2];
}
```

```cpp
struct ScanParameters {
  std::string mode = "fast";
  std::vector<std::int64_t> channels{1, 2};

  static std::vector<Parameter> definition() {
    return {Parameter::of<&ScanParameters::mode>("Mode", {.choices = {"fast", "slow"}}),
            Parameter::of<&ScanParameters::channels>("Channels", {.min_items = 1, .max_items = 8})};
  }
};
```

## Take a File

A file parameter shows a file picker. The default can be a file you ship with the plugin:

```rust
#[derive(dokime::Parameters)]
struct ProfileParameters {
    #[dokime(label = "Load Profile", default = "assets/profile.csv", media_types = ["text/csv"])]
    profile: File,
}
```

```python
from dokime_sdk.templates import File


class ProfileParameters(Parameters):
    profile: Parameter[File] = Parameter("Load Profile", default=File.asset("assets/profile.csv"), media_types=["text/csv"])
```

```csharp
public sealed class ProfileParameters : Parameters
{
  [Parameter("Load Profile", MediaTypes = ["text/csv"])]
  public Dokime.Templates.File Profile { get; init; } = Dokime.Templates.File.Shipped("assets/profile.csv");
}
```

```cpp
struct ProfileParameters {
  dokime::File profile = dokime::File::shipped("assets/profile.csv");

  static std::vector<Parameter> definition() {
    return {Parameter::of<&ProfileParameters::profile>("Load Profile", {.media_types = {"text/csv"}})};
  }
};
```

During the run, the file's path points to a local copy that a step can open.

## Choose Steps From the Parameters

Normally a case runs every step and criterion you declared, in order. When the parameters decide what runs, build the case
yourself. This test makes one step per channel:

```rust
#[derive(dokime::Parameters)]
struct ChannelParameters {
    #[dokime(label = "Channels", default = [1, 2, 3])]
    channels: Vec<i64>,
}

struct ChannelTest;

impl ChannelTest {
    async fn measure(ctx: &Context, channel: i64) -> Result<()> {
        ctx.note(format!("Measuring channel {channel}")).await?;
        Ok(())
    }

    fn template() -> Template {
        let materialize = Materializer::new(|parameters: ChannelParameters| {
            let steps = parameters.channels.into_iter().map(|channel| Step {
                identifier: format!("channel_{channel}"),
                ..Step::with_arguments(format!("Channel {channel}"), Self::measure, channel)
            });
            Ok(Case { steps: Some(steps.collect()), ..Case::default() })
        });
        Template {
            parameters: TemplateParameters::of::<ChannelParameters>(),
            steps: vec![Step::with_arguments("Measure", Self::measure, 1)],
            materialize: Some(materialize),
            ..Template::of::<Self>()
        }
    }
}
```

```python
from dokime_sdk.templates import Case, Step, materialize


class ChannelParameters(Parameters):
    channels: Parameter[list[int]] = Parameter("Channels", default=[1, 2, 3])


class ChannelTest(TestTemplate):
    parameters: ChannelParameters

    @materialize
    def build(self) -> Case:
        return Case(
            steps=[
                Step(f"Channel {channel}", self.measure, identifier=f"channel_{channel}", arguments={"channel": channel})
                for channel in self.parameters.channels
            ]
        )

    @step("Measure")
    async def measure(self, ctx, *, channel: int):
        await ctx.note(f"Measuring channel {channel}")
```

```csharp
public sealed class ChannelParameters : Parameters
{
  [Parameter("Channels")]
  public IReadOnlyList<long> Channels { get; init; } = [1, 2, 3];
}

public sealed class ChannelTest : TestTemplate<ChannelParameters>
{
  public override Case Materialize() => new()
  {
    Steps = [.. Parameters.Channels.Select(channel => new Step($"Channel {channel}", Measure)
    {
      Identifier = $"channel_{channel}",
      Arguments = new() { ["channel"] = channel },
    })],
  };

  [Step("Measure")]
  public async Task Measure(Context context, long channel)
  {
    await context.NoteAsync($"Measuring channel {channel}");
  }
}
```

```cpp
struct ChannelParameters {
  std::vector<std::int64_t> channels{1, 2, 3};

  static std::vector<Parameter> definition() {
    return {Parameter::of<&ChannelParameters::channels>("Channels")};
  }
};

class ChannelTest : public TestTemplate {
public:
  ChannelParameters parameters;

  Case materialize() {
    std::vector<Step> steps;
    for (const auto channel : parameters.channels) {
      const auto name = std::to_string(channel);
      steps.push_back(Step::method<&ChannelTest::measure>("Channel " + name, {.identifier = "channel_" + name, .arguments = {channel}}));
    }
    return {.steps = std::move(steps)};
  }

  void measure(Context &ctx, std::int64_t channel) {
    ctx.note("Measuring channel " + std::to_string(channel));
  }

  static Template definition() {
    return Template::from<ChannelTest>({}, {.steps = {Step::method<&ChannelTest::measure>("Measure")}});
  }
};
```

Build the steps from the parameters alone, never from the time or a device. Dokime builds the case twice: when you add it to
a cycle and again when it runs.

## Related

- [Run a Test](../app/run-tests.md): how an operator fills in the values.
- [Life of a Test](../../explanation/life-of-a-test.md): when a case is built and when it runs.
- [Test Behavior](../../reference/test-behavior.md#parameters): the types a parameter can have.
