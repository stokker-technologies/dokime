# Ask the Operator

Some checks need eyes or hands. A **prompt** pauses the step until someone answers, and stores the answer with the run.

![A paused run asking the operator to inspect a charger](../../screenshots/prompt-light.png)

## Ask a Question

Give the question and the buttons to choose from. You get back the text of the button:

```rust
struct Inspected {
    answer: String,
}

async fn inspect(ctx: &Context) -> Result<()> {
    let answer = ctx.ask("Is the enclosure intact?", &["Yes", "No"]).await?;
    ctx.set(Inspected { answer }); // Keep it for a criterion.
    Ok(())
}
```

```python
class InspectTest(TestTemplate):
    @step("Inspect")
    async def inspect(self, ctx):
        self.answer = await ctx.prompt("Is the enclosure intact?", choices=["Yes", "No"])
```

```csharp
public sealed class InspectTest : TestTemplate
{
  private string answer = "";

  [Step("Inspect")]
  public async Task Inspect(Context context)
  {
    answer = await context.PromptAsync("Is the enclosure intact?", ["Yes", "No"]);
  }
}
```

```cpp
class InspectTest : public TestTemplate {
public:
  std::string answer;

  void inspect(Context &ctx) {
    answer = ctx.prompt("Is the enclosure intact?", {"Yes", "No"});
  }
};
```

What you keep this way lasts for one run, so a criterion can read the answer later. Without choices, the operator only
confirms.

## Ask for Values

Declare a form when you need more than a button. Its fields work like [parameters](parameters.md), with units, limits and
choices:

```rust
#[derive(dokime::Prompt)]
#[dokime(label = "Charger Inspection", description = "Look at the indicator.")]
struct Inspection {
    #[dokime(label = "Supply Voltage", unit = "V", required)]
    supply: Option<f64>,
    #[dokime(label = "Note", default = "")]
    note: String,
}
```

```python
from dokime_sdk.templates import Parameter, Prompt


class Inspection(Prompt):
    label = "Charger Inspection"
    description = "Look at the indicator."
    supply: Parameter[float] = Parameter("Supply Voltage", unit="V", min=0)
    note: Parameter[str] = Parameter("Note", default="")
```

```csharp
public sealed class Inspection : Prompt
{
  public override string Label => "Charger Inspection";
  public override string Description => "Look at the indicator.";

  [Parameter("Supply Voltage", Unit = "V", Required = true)]
  public double? Supply { get; init; }

  [Parameter("Note")]
  public string Note { get; init; } = "";
}
```

```cpp
struct Inspection {
  std::optional<double> supply;
  std::string note;

  static Prompt definition() {
    return {.label = "Charger Inspection",
            .description = "Look at the indicator.",
            .fields = {Parameter::of<&Inspection::supply>("Supply Voltage", {.unit = "V", .required = true}),
                       Parameter::of<&Inspection::note>("Note")}};
  }
};
```

Open it with the values you already know. You get the same form back, as the operator submitted it:

```rust
let inspection = ctx.prompt(Inspection { note: "Fan on".into(), ..Default::default() }, None).await?;
ctx.note(format!("Supply at {} V", inspection.supply.unwrap_or_default())).await?;
```

```python
inspection = await ctx.prompt(Inspection(note="Fan on"))
await ctx.note(f"Supply at {inspection.supply} V")
```

```csharp
var inspection = await context.PromptAsync(new Inspection { Note = "Fan on" });
await context.NoteAsync($"Supply at {inspection.Supply} V");
```

```cpp
const auto inspection = ctx.prompt(Inspection{.note = "Fan on"});
ctx.note("Supply at " + std::to_string(*inspection.supply) + " V");
```

The supply voltage starts empty, and the form can't be submitted without it.

## Handle Cancel

Every prompt has a **Cancel** button. Cancelling fails the step, unless you catch it and go on:

```rust
let swapped = match ctx.ask("Swap the cable now?", &["Done"]).await {
    Ok(_) => true,
    Err(error) if error.code() == PROMPT_CANCELLED => false,
    Err(error) => return Err(error),
};
```

```python
from dokime_sdk.templates import PromptCancelled

try:
    await ctx.prompt("Swap the cable now?", choices=["Done"])
    swapped = True
except PromptCancelled:
    swapped = False
```

```csharp
bool swapped;
try
{
  await context.PromptAsync("Swap the cable now?", ["Done"]);
  swapped = true;
}
catch (PromptCancelledException)
{
  swapped = false;
}
```

```cpp
bool swapped = true;
try {
  ctx.prompt("Swap the cable now?", {"Done"});
} catch (const PromptCancelled &) {
  swapped = false;
}
```

## Answer Without an Operator

A script or a CI job can answer for you:

- In a script, [answer prompts from code](../automation/scripts.md#answer-prompts).
- In a test of your plugin, [state the answers up front](testing.md#answer-prompts).
- In a terminal, use [`dokime execution prompt answer`](../automation/terminal.md#answer-a-prompt).
