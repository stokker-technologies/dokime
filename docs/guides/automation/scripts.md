# Run Tests From a Script

Everything the desktop app does with a test, a script can do too. That's useful for a run every night, for the same twenty
load points on each new board, or for one step in a longer process.

A script connects to a **host**, which is the program that runs the tests. The desktop app contains one. For a PC without a
screen, start one with `dokime server`.

## Connect

Without an argument, `connect` takes the address from the environment variable `DOKIME_REMOTE` or from a `.env` file, so the
same script works on every bench:

```rust
use dokime::{ConnectionSettings, connect, connect_with};

let client = connect().await?;

let settings = ConnectionSettings { target: Some("lab.pair".into()), ..Default::default() };
let lab = connect_with(settings).await?;
```

```python
from dokime_sdk import connect

client = await connect()

lab = await connect("lab.pair")
```

```csharp
using Dokime;

await using var client = await Client.ConnectAsync();

await using var lab = await Client.ConnectAsync(new ConnectionSettings { Remote = "lab.pair" });
```

```cpp
#include <dokime/client.hpp>

auto client = dokime::connect();

auto lab = dokime::connect({.remote = "lab.pair"});
```

On the same PC, the address looks like `http://127.0.0.1:7000`. For another PC you need an access file, as described in
[Reach a Bench From Another PC](../hosts/remote-access.md).

## Run One Test

`run` creates the case, runs it, waits and gives you the finished result:

```rust
client.plugins().register(plugin()).await?; // Not needed if the plugin is installed on the host.

let run = client.run::<LoadTest>(LoadParameters { load: 20.0 }).await?;
println!("{:?}", run.outcome().await?.status);
```

```python
await client.plugins.register(BenchPlugin())  # Not needed if the plugin is installed on the host.

run = await client.run(LoadTest, LoadParameters(load=20.0))
print(run.outcome.status.name)
```

```csharp
await client.Plugins.RegisterAsync(new BenchPlugin()); // Not needed if the plugin is installed on the host.

var run = await client.RunAsync<LoadTest>(new LoadParameters { Load = 20.0 });
Console.WriteLine((await run.OutcomeAsync()).Status);
```

```cpp
client.plugins().register_plugin(BenchPlugin{}); // Not needed if the plugin is installed on the host.

auto run = client.run<LoadTest>({.load = 20.0});
std::cout << "Passed: " << (run.outcome().status == dokime::ResultStatus::Passed) << '\n';
```

## Run Several Cases Together

For more control, do the steps yourself: make the cases, open a **cycle** to hold their results, run each case in it, and
close the cycle at the end.

```rust
let loads = [10.0, 20.0, 40.0].map(|load| LoadParameters { load });
let cases = client.cases().create::<LoadTest>(loads).await?;
let cycle = client.cycle("Board 7").await?;
for case in &cases {
    let execution = cycle.execution(case).await?;
    let mut progress = execution.run();
    while let Some(update) = progress.next().await? {
        println!("{}: {}", case.label(), update.phase);
    }
    let outcome = execution.seal().await?;
    println!("{}: {:?}", case.label(), outcome.status);
}
cycle.seal().await?;
```

```python
loads = [LoadParameters(load=load) for load in (10.0, 20.0, 40.0)]
cases = await client.cases.create(LoadTest, loads)
cycle = await client.cycle(label="Board 7")
for case in cases:
    execution = await cycle.execution(case)
    async for progress in execution.run():
        print(case.label, progress.phase)
    outcome = await execution.seal()
    print(case.label, outcome.status.name)
await cycle.seal()
```

```csharp
var loads = new[] { 10.0, 20.0, 40.0 }.Select(load => new LoadParameters { Load = load }).ToList();
var cases = await client.Cases.CreateAsync<LoadTest>(loads);
var cycle = await client.CycleAsync("Board 7");
foreach (var testCase in cases)
{
  var execution = await cycle.ExecutionAsync(testCase);
  await foreach (var progress in execution.RunAsync())
    Console.WriteLine($"{testCase.Label}: {progress.Phase}");
  var outcome = await execution.SealAsync();
  Console.WriteLine($"{testCase.Label}: {outcome.Status}");
}
await cycle.SealAsync();
```

```cpp
const auto cases = client.cases().create<LoadTest>({{.load = 10.0}, {.load = 20.0}, {.load = 40.0}});
auto cycle = client.cycle("Board 7");
for (const auto &test_case : cases) {
  auto execution = cycle.execution(test_case);
  auto progress = execution.run();
  while (const auto update = progress.next())
    std::cout << test_case.label() << ": " << update->phase << '\n';
  const auto outcome = execution.seal();
  std::cout << test_case.label() << ": " << (outcome.status == dokime::ResultStatus::Passed ? "passed" : "not passed") << '\n';
}
cycle.seal();
```

If you create cases without parameters, you get the ones the test declares with its defaults and sweeps. While a script
runs, you can watch it in the desktop app connected to the same host.

## Answer Prompts

If the test [asks the operator](../tests/prompts.md), give `run` the answers. Name a question by its text and a form by its
label:

```rust
use dokime::client::{Answers, PromptAnswer, RunOptions};

let intact = ("Is the enclosure intact?".into(), PromptAnswer::Choice("Yes".into()));
let answers = Answers::Named([intact].into());
let run = client.run_with::<InspectTest>((), RunOptions { answers }).await?;
```

```python
run = await client.run(InspectTest, answers={"Is the enclosure intact?": "Yes"})
```

```csharp
var answers = new Answers { ["Is the enclosure intact?"] = "Yes" };
var run = await client.RunAsync<InspectTest>(answers: answers);
```

```cpp
const dokime::Answers answers{.named = {{"Is the enclosure intact?", {.choice = "Yes"}}}};
auto run = client.run<InspectTest>({}, answers);
```

If someone sits at the script instead, they can answer there: Python, C# and C++ clients take a function with `on_prompt`
(`OnPrompt` in C#). Any other client connected to the host, such as the desktop app, can answer as well.

## Read the Data

A finished run gives you its samples and records with the types you declared:

```rust
let samples = run.samples(Rail::stream()).read().await?;
let points = run.records(LoadPoint::record()).read().await?;
println!("{} samples, {} load points", samples.len(), points.len());
```

```python
samples = run.samples(Rail).to_polars()  # A Polars data frame.
points = run.records(LoadPoint).read()
print(len(samples), "samples,", len(points), "load points")
```

```csharp
var samples = await run.Samples<Rail>().ReadAsync();
var points = await run.Records<LoadPoint>().ReadAsync();
Console.WriteLine($"{samples.Count} samples, {points.Count} load points");
```

```cpp
const auto samples = run.samples<Rail>().read();
const auto points = run.records<LoadPoint>().read();
std::cout << samples.size() << " samples, " << points.size() << " load points\n";
```

## Save the Results

Save the evidence of a whole cycle, which holds every sample, file and verdict in one ZIP. Rust and Python also save the report
beside it:

```rust
let (report, evidence) = cycle.save("results").await?;
```

```python
report, evidence = await cycle.save("results")
```

```csharp
await File.WriteAllBytesAsync("evidence.zip", await cycle.EvidenceAsync());
```

```cpp
const auto evidence = cycle.evidence();
std::ofstream("evidence.zip", std::ios::binary).write(reinterpret_cast<const char *>(evidence.data()), evidence.size());
```

You can open the ZIP later without a host. [Analyze the Evidence](../../tutorials/analyze-evidence.md) shows how.
