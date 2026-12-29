# Test Your Plugin

A test procedure is code, and code has bugs. Run your templates automatically before they reach a bench.

- **Python, C# and C++** start an empty, throwaway host for the test and delete it afterwards. They need the `dokime` command
  on your `PATH`, which a project made with `dokime plugin new` installs for you.
- **Rust** runs a template in memory with its `Harness`. The clock jumps instead of waiting, so an hour of sleeping takes no
  time.

The examples run a template `LoadTest` with a parameter `load`, from a plugin `BenchPlugin`.

## Run a Case

```rust
use dokime::Result;
use dokime::testing::{CaseParameters, Harness};

#[tokio::test]
async fn a_low_load_passes() -> Result<()> {
    let harness = Harness {
        parameters: CaseParameters::of(LoadParameters { load: 5.0 }),
        ..Harness::new(plugin(), "bench.power.load")
    };
    let report = harness.run().await?;
    assert!(report.passed());
    Ok(())
}
```

```python
import unittest

from dokime_sdk import ResultStatus
from dokime_sdk.testing import host


class LoadTests(unittest.IsolatedAsyncioTestCase):
    async def test_a_low_load_passes(self):
        async with host() as client:
            await client.plugins.register(BenchPlugin())
            run = await client.run(LoadTest, LoadParameters(load=5.0))
        self.assertEqual(run.outcome.status, ResultStatus.PASSED)
```

```csharp
await using var host = await TestHost.StartAsync();
await host.Client.Plugins.RegisterAsync(new BenchPlugin());

var run = await host.Client.RunAsync<LoadTest>(new LoadParameters { Load = 5.0 });
var outcome = await run.OutcomeAsync();
if (outcome.Status != ResultStatus.Passed)
  throw new InvalidOperationException($"Expected a Pass, Not {outcome.Status}");
```

```cpp
dokime::testing::TestHost host;
host.client().plugins().register_plugin(BenchPlugin{});

auto run = host.client().run<LoadTest>({.load = 5.0});
if (run.outcome().status != dokime::ResultStatus::Passed)
  throw std::runtime_error("Expected a Pass");
```

A throwaway host has its own temporary folder and credentials, so nothing touches your real data. If the template has a
sweep, `run_all` (`RunAllAsync` in C#) runs every case and returns one result for each.

## Answer Prompts

State the answers before the run. Name a question by its text and a form by its label. In Rust, use the identifier instead, which
is the template's followed by `question` or the name of the form:

```rust
let harness = Harness {
    answers: vec![Answer { prompt: "bench.power.inspect.question".into(), reply: Reply::Choose("Yes".into()) }],
    ..Harness::new(plugin(), "bench.power.inspect")
};
let report = harness.run().await?;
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

On a throwaway host, a question you didn't answer ends the run with an error instead of waiting forever. So does an answer to a
question the test never asked, which catches a renamed prompt. The Rust harness takes the first choice instead.

## Look at the Data

Check more than the verdict. A finished run gives you its records and samples:

```rust
let points = report.records(LoadPoint::record())?;
assert_eq!(points.len(), 3);
```

```python
points = run.records(LoadPoint).read()
self.assertEqual(len(points), 3)
```

```csharp
var points = await run.Records<LoadPoint>().ReadAsync();
Console.WriteLine($"{points.Count} load points");
```

```cpp
const auto points = run.records<LoadPoint>().read();
std::cout << points.size() << " load points\n";
```

## Check Only the Declarations

This finds duplicate names, wrong defaults and similar mistakes in a second, without running anything:

```sh
dokime plugin check .
```

## Related

- [Run Tests in CI](../automation/ci.md)
- [Run Tests From a Script](../automation/scripts.md): the same client, against a real host.
