# Dokime Rust SDK

**Prove it works, in Rust.**
Write hardware tests for [Dokime](https://github.com/stokker-technologies/dokime) and run them on any host. Needs Rust 1.101 or later.

[![crates.io](https://img.shields.io/crates/v/dokime)](https://crates.io/crates/dokime)
[![docs.rs](https://img.shields.io/docsrs/dokime)](https://docs.rs/dokime)

[Install](#install) · [Write a Test](#write-a-test) · [Guide](https://github.com/stokker-technologies/dokime/blob/dev/docs/guides/sdks/rust.md) · [Docs](https://github.com/stokker-technologies/dokime/blob/dev/docs/index.md) · [Releases](https://github.com/stokker-technologies/dokime/releases)

## Install

```sh
cargo add dokime
cargo add tokio --features macros,rt-multi-thread
```

Or start from a working project with the [`dokime` command](https://github.com/stokker-technologies/dokime#install):

```sh
dokime plugin new my-project --lang rust
cd my-project
mise trust
dokime plugin dev .   # try it on a throwaway host
```

## Write a Test

One file declares a stream, a step and a limit, then runs the test on a host.

```rust
use std::time::Duration;

use dokime::plugin::{Observer, ObserverType, Schedule};
use dokime::templates::{Check, Context, Criterion, Step, Template};
use dokime::{Plugin, Result, Suite, connect, operations};

#[derive(dokime::Stream)]
#[dokime(package = "bench")]
struct Temperature {
    #[dokime(label = "Part", unit = "°C")]
    part: f64,
}

#[derive(Default)]
struct Thermocouple;

impl Schedule for Thermocouple {
    const INTERVAL: Duration = Duration::from_millis(100);
}

impl Observer for Thermocouple {
    type Streams = Temperature;

    async fn sample(&mut self, _: &operations::Context) -> Result<Temperature> {
        Ok(Temperature { part: 84.2 }) // read your instrument here
    }
}

struct ThermalSoak;

async fn soak(ctx: &Context) -> Result<()> {
    ctx.sleep(Duration::from_secs(5)).await
}

async fn below_limit(ctx: &Context) -> Result<Check> {
    let part = ctx.statistics(Temperature::part()).step(soak).read().await?;
    Ok(Check { max: Some(95.0.into()), unit: "°C".into(), ..Check::new("Highest Temperature", part.max) })
}

struct Climate;
struct Bench;

fn bench() -> Plugin {
    let template = Template {
        observers: vec![ObserverType::of::<Thermocouple>()],
        steps: vec![Step::new("Soak", soak)],
        criteria: vec![Criterion::new("Stays Below Limit", below_limit)],
        ..Template::of::<ThermalSoak>()
    };
    let suite = Suite { identifier: "bench.climate".into(), templates: vec![template], ..Suite::of::<Climate>() };
    Plugin { suites: vec![suite], ..Plugin::of::<Bench>("0.1.0") }
}

#[tokio::main]
async fn main() -> Result<()> {
    let client = connect().await?; // DOKIME_REMOTE: a host address or .pair file
    client.plugins().register(bench()).await?;
    let run = client.run::<ThermalSoak>(()).await?;
    println!("{:?}", run.outcome().await?.status);
    client.close().await
}
```

Set `DOKIME_REMOTE` to a running host, such as `http://127.0.0.1:7000`, and run it. The run, its samples and the checked
limit are stored there, and the desktop app shows them live. Without a host, `dokime server --endpoint 127.0.0.1:7000
--storage ./data` starts one.

A suite's identifier starts with its plugin's, as in `bench.climate`. `dokime::testing::Harness` runs a template under
`cargo test` without a host.

## Learn More

- [Rust guide](https://github.com/stokker-technologies/dokime/blob/dev/docs/guides/sdks/rust.md): parameters, observers, prompts, files, operations and the client.
- [API reference](https://docs.rs/dokime) on docs.rs.
- [Starter](https://github.com/stokker-technologies/dokime/tree/dev/sdk/rust/examples/starter): the project `dokime plugin new` creates.

## Development

From a [checkout of this repository](https://github.com/stokker-technologies/dokime#build):

```sh
mise -C sdk/rust run build
mise -C sdk/rust run test -- --layer unit
mise -C sdk/rust run test
```

`dokime plugin new my-project --lang rust --from .` (or `DOKIME_NEW_FROM`) creates a
starter from this checkout with a Cargo path dependency on its Rust SDK. The
explicit argument wins over the environment. Without either, the command uses
its embedded starter and the published crate.
