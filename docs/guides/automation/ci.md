# Run Tests in CI

A build server can run your tests on every change. There are two reasons to do it, and they need different setups.

| | Where the test runs | What it proves |
| --- | --- | --- |
| **Test your plugin** | On the build server, with simulated instruments | Your procedures still work and judge correctly |
| **Test your hardware** | On a bench, started by the build server | The firmware you just built works on the real device |

## Test Your Plugin

Write tests as described in [Test Your Plugin](../tests/testing.md). A project from `dokime plugin new` brings the rest: its
`mise.toml` names every tool, the `dokime` command included, and `mise run test` runs the tests.

On GitHub Actions:

```yaml title=".github/workflows/test.yml"
on: [push]

jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - uses: jdx/mise-action@v4
      - run: mise run check
      - run: mise run test
```

Any other build server works the same way: install [mise](https://mise.jdx.dev), then run `mise install` and the two tasks.

## Test Your Hardware

Here the bench has the instruments, so a host runs there all the time and has your plugin installed. The build server is only a
client.

1. On the bench, start a host and create an access file for the build server, as in
   [Reach a Bench From Another PC](../hosts/remote-access.md#share-from-a-pc-without-a-screen).
2. Store the content of the file as a secret of your build server. Whoever has it can move your hardware.
3. Let the job write it back to a file and run a [script](scripts.md):

```yaml title=".github/workflows/bench.yml"
on:
  push:
    branches: [main]

concurrency: bench # Only one job at a time may use the bench.

jobs:
  bench:
    runs-on: [self-hosted, lab-network]
    steps:
      - uses: actions/checkout@v7
      - uses: jdx/mise-action@v4
      - run: echo "$BENCH" > bench.pair
        env:
          BENCH: ${{ secrets.BENCH_PAIR }}
      - run: uv run python run.py
        env:
          DOKIME_REMOTE: bench.pair
      - uses: actions/upload-artifact@v7
        if: always()
        with:
          name: results
          path: results/
```

The runner needs to reach the bench over the network, which a runner in the cloud usually can't. That's why the example uses a
self-hosted one.

## Fail the Build When a Test Fails

A test that fails is a normal result for Dokime, not an error, so your script ends well either way. Tell the build server
yourself:

```rust
if run.outcome().await?.status != ResultStatus::Passed {
    std::process::exit(1);
}
```

```python
if run.outcome.status is not ResultStatus.PASSED:
    raise SystemExit("The test did not pass")
```

```csharp
if ((await run.OutcomeAsync()).Status != ResultStatus.Passed)
  Environment.Exit(1);
```

```cpp
if (run.outcome().status != dokime::ResultStatus::Passed)
  return 1;
```

Save the report before that line. A failed run is when you need it most.
