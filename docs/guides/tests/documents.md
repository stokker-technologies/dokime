# Lay Out the Report

A **document** says what a result page shows and in which order. You write it once. The app shows it live, and the report
shows the same page.

Parameters, steps, criteria, notes and pictures always appear, so a document holds only what is particular to your test:
its plots, figures and explanations.

The examples start with these imports:

```rust
use dokime::documents::*;
use dokime::templates::*;
```

```python
from dokime_sdk.templates import Document, Repeat, Section, Summary, Text, Tile, TimeSeries
```

```csharp
using Dokime.Documents;
using Dokime.Templates;
```

```cpp
#include <dokime/documents.hpp>
#include <dokime/plugin.hpp>

using namespace dokime::documents;
using namespace dokime::templates;
```

## Write a Document

A document has sections, and a section has cards. This one shows two figures above a plot:

```rust
fn report() -> Document {
    let lowest = Tile { label: "Lowest".into(), value: Some(Rail::voltage().min()), ..Default::default() };
    let highest = Tile { label: "Highest".into(), value: Some(Rail::voltage().max()), ..Default::default() };
    let figures = Summary { tiles: vec![lowest, highest], ..Default::default() };
    let rail = TimeSeries { y: vec![Rail::voltage().into()], ..Default::default() };
    let output = Section { cards: vec![figures.into(), rail.into()], ..Section::new("Output") };
    Document { sections: vec![output], ..Document::new("Load Test") }
}
```

```python
figures = Summary(tiles=[Tile("Lowest", Rail.voltage.min()), Tile("Highest", Rail.voltage.max())])
rail = TimeSeries("Rail", y=[Rail.voltage])
output = Section("Output", cards=[figures, rail])
report = Document("Load Test", sections=[output])
```

```csharp
public static class Reports
{
  private static readonly Summary Figures = new()
  {
    Tiles = [new("Lowest", Rail.Field(row => row.Voltage).Min()), new("Highest", Rail.Field(row => row.Voltage).Max())],
  };
  private static readonly TimeSeries Voltage = new("Rail") { Y = [Rail.Field(row => row.Voltage)] };
  private static readonly Section Output = new("Output") { Cards = [Figures, Voltage] };

  public static readonly Document Load = new("Load Test") { Sections = [Output] };
}
```

```cpp
Document report() {
  const auto voltage = Rail::field(&Rail::voltage);
  const Summary figures{.tiles = {{.label = "Lowest", .value = voltage.min()}, {.label = "Highest", .value = voltage.max()}}};
  const TimeSeries rail{.label = "Rail", .y = {voltage}};
  const Section output{.label = "Output", .cards = {figures, rail}};
  return {.label = "Load Test", .sections = {output}};
}
```

These cards are available:

| Card | Shows |
| --- | --- |
| Any [plot](plots.md) | The plot |
| `Summary` | Figures as tiles, each one a calculated value |
| `Records` | The records of the run as tables |
| `Text` | Your own words, in Markdown |
| `Traceability` | Versions, serial numbers and the operator |
| `Layout` | Other cards side by side |

## Attach It to the Test

```rust
fn template() -> Template {
    Template {
        execution_document: Some(report().into()),
        cycle_document: Some(report().into()),
        ..Template::of::<LoadTest>()
    }
}
```

```python
class LoadTest(TestTemplate):
    observers = (RailObserver,)
    execution_document = report
    cycle_document = report
```

```csharp
public sealed class LoadTest : TestTemplate
{
  public override IReadOnlyList<Observer> Observers => [new RailObserver()];
  public override Document ExecutionDocument => Reports.Load;
  public override Document CycleDocument => Reports.Load;
}
```

```cpp
class LoadTest : public TestTemplate {
public:
  static Template definition() {
    return Template::from<LoadTest>({}, {.execution_document = report(),
                                         .cycle_document = report(),
                                         .observers = {Observer::from<RailObserver>()}});
  }
};
```

The **execution document** shows one run. The **cycle document** shows all runs of this test in a cycle together: a plot draws
one line per run, and tiles become a table with one row per run. The same document often serves for both.

## Put Cards Side by Side

A section is twelve columns wide. Tell each card how many to take:

```rust
let voltage = TimeSeries { y: vec![Rail::voltage().into()], columns: Some(8), ..Default::default() };
let current = TimeSeries { y: vec![Rail::current().into()], columns: Some(4), ..Default::default() };
let output = Section { cards: vec![voltage.into(), current.into()], ..Section::new("Output") };
```

```python
voltage = TimeSeries("Voltage", y=[Rail.voltage], columns=8)
current = TimeSeries("Current", y=[Rail.current], columns=4)
output = Section("Output", cards=[voltage, current])
```

```csharp
var voltage = new TimeSeries("Voltage") { Y = [Rail.Field(row => row.Voltage)], Columns = 8 };
var current = new TimeSeries("Current") { Y = [Rail.Field(row => row.Current)], Columns = 4 };
var output = new Section("Output") { Cards = [voltage, current] };
```

```cpp
const TimeSeries voltage{.label = "Voltage", .y = {Rail::field(&Rail::voltage)}, .columns = 8};
const TimeSeries current{.label = "Current", .y = {Rail::field(&Rail::current)}, .columns = 4};
const Section output{.label = "Output", .cards = {voltage, current}};
```

On a narrow screen the cards stack. For a grid inside a section, put cards into a `Layout` with relative widths, such as 2
and 1.

## Explain the Test

A short text helps whoever reads the report in a year. It can hold Markdown:

```rust
let setup = Text {
    label: "Setup".into(),
    markdown: "Probe on the output connector, **20 MHz** bandwidth limit.".into(),
    ..Default::default()
};
```

```python
setup = Text("Setup", "Probe on the output connector, **20 MHz** bandwidth limit.")
```

```csharp
var setup = new Text("Setup", "Probe on the output connector, **20 MHz** bandwidth limit.");
```

```cpp
const Text setup{.label = "Setup", .markdown = "Probe on the output connector, **20 MHz** bandwidth limit."};
```

## Repeat a Section per Channel

`Repeat` makes one section for each distinct value of a field, so you don't have to know the channels in advance:

```rust
#[derive(dokime::Record)]
#[dokime(package = "bench")]
struct Reading {
    #[dokime(label = "Channel")]
    channel: String,
    #[dokime(label = "Voltage", unit = "V")]
    voltage: f64,
}

fn channels() -> Section {
    let repeat = Repeat { value: Some(Reading::channel().into()), ..Default::default() };
    Section { cards: vec![Records::default().into()], repeat: Some(repeat), ..Section::new("Channels") }
}
```

```python
from dokime_sdk.templates import Field, Record, Records


class Reading(Record):
    channel: Field[str] = Field("Channel")
    voltage: Field[float] = Field("Voltage", unit="V")


channels = Section("Channels", cards=[Records()], repeat=Repeat(Reading.channel))
```

```csharp
public sealed class Reading : Record<Reading>
{
  [Field("Channel")]
  public string Channel { get; init; } = "";

  [Field("Voltage", Unit = "V")]
  public double Voltage { get; init; }

  public static readonly Section Channels = new("Channels")
  {
    Cards = [new Records()],
    Repeat = new Repeat(Reading.Field(row => row.Channel)),
  };
}
```

```cpp
struct Reading : Record<Reading> {
  std::string channel;
  double voltage = 0;

  static Row definition() {
    return {.label = "Reading",
            .fields = {Field::of<&Reading::channel>("Channel"), Field::of<&Reading::voltage>("Voltage", {.unit = "V"})}};
  }
};

Section channels() {
  return {.label = "Channels", .cards = {Records{}}, .repeat = Repeat{.value = Reading::field(&Reading::channel)}};
}
```

## Add a Card During the Run

Sometimes a step finds something you couldn't plan for. It can add a card to a section of the execution document:

```rust
let finding = Text { label: "Finding".into(), markdown: "Ripple doubled above 30 A.".into(), ..Default::default() };
ctx.document(DocumentPart::Card(Box::new(finding.into())), "output").await?;
```

```python
await ctx.document(Text("Finding", "Ripple doubled above 30 A."), section="output")
```

```csharp
await context.DocumentAsync(new Text("Finding", "Ripple doubled above 30 A."), section: "output");
```

```cpp
ctx.document(Text{.label = "Finding", .markdown = "Ripple doubled above 30 A."}, "output");
```

`output` is the section's identifier, its label in lower case with underscores.
