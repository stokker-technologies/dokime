---
title: Rust
description: Set up the Dokime SDK for Rust, and what is particular to it.
---

The [`dokime`](https://crates.io/crates/dokime) crate writes test plugins and drives a running host.

## Start a Project

```sh
dokime plugin new my-project --lang rust
cd my-project
mise trust
dokime plugin dev .
```

This creates a working project and opens it in the app. To use the crate in a project you
already have, run `cargo add dokime`.

## A Complete Test

Hold a load, sample the output and check that it stays in regulation, at three currents:

```rust title="src/plugin/suites/load.rs"
use std::time::Duration;

use dokime::documents::{Document, Section, TimeSeries};
use dokime::plugin::{Observer, ObserverType, Schedule};
use dokime::templates::{Check, Context, Criterion, Step, Template, TemplateParameters};
use dokime::{Result, Suite, operations};

#[derive(dokime::Stream)]
#[dokime(package = "bench")]
struct Rail {
    #[dokime(label = "Output Voltage", unit = "V")]
    voltage: f64,
}

#[derive(Default)]
struct RailObserver;

impl Schedule for RailObserver {
    const INTERVAL: Duration = Duration::from_millis(50);
}

impl Observer for RailObserver {
    type Streams = Rail;

    async fn sample(&mut self, _: &operations::Context) -> Result<Rail> {
        Ok(Rail { voltage: 12.0 })
    }
}

#[derive(dokime::Parameters)]
struct LoadParameters {
    #[dokime(label = "Load", unit = "A", sweep = [10.0, 20.0, 40.0])]
    load: f64,
}

struct LoadTest;

impl LoadTest {
    async fn hold(ctx: &Context) -> Result<()> {
        let load = ctx.parameters::<LoadParameters>()?.load;
        ctx.note(format!("Holding {load} A")).await?;
        ctx.sleep(Duration::from_secs(5)).await
    }

    async fn regulated(ctx: &Context) -> Result<Check> {
        let voltage = ctx.statistics(Rail::voltage()).read().await?;
        Ok(Check { min: Some(11.88.into()), unit: "V".into(), ..Check::new("Lowest Voltage", voltage.min) })
    }

    fn template() -> Template {
        let rail = TimeSeries { y: vec![Rail::voltage().into()], ..Default::default() };
        let output = Section { cards: vec![rail.into()], ..Section::new("Output") };
        let report = Document { sections: vec![output], ..Document::new("Load Test") };
        Template {
            parameters: TemplateParameters::of::<LoadParameters>(),
            observers: vec![ObserverType::of::<RailObserver>()],
            steps: vec![Step::new("Hold", Self::hold)],
            criteria: vec![Criterion::new("Output in Regulation", Self::regulated)],
            execution_document: Some(report.into()),
            ..Template::of::<Self>()
        }
    }
}

struct PowerSuite;

pub fn suite() -> Suite {
    Suite { identifier: "my_project.power".into(), templates: vec![LoadTest::template()], ..Suite::of::<PowerSuite>() }
}
```

List the suite in the plugin with `suites: vec![suites::load::suite()]`.

## Good to Know

**Values are structs.** You declare a test, a step or a plot as a struct with public fields. `..Template::of::<Self>()` fills in the
fields you leave out.

**Wait with `ctx.sleep`.** It follows the test's clock, so Pause and Stop work. `tokio::time::sleep` doesn't know about either.

**All handlers of a plugin share one thread.** While one waits at an `.await`, the others run. A driver that blocks holds them all up,
sampling included. Move it with `tokio::task::spawn_blocking`.

**Errors end the step.** Return `Err(dokime::Error::Invalid(text))`, or use `?`. Wrap your own error type with
`dokime::Error::other(error)`.

## Read On

- [Write Tests](../tests/parameters.md): one guide per task. Choose your language once, and every example follows.
- [Set Up a Plugin Project](../plugins/project.md): what the files are for.
- [Rust Reference](../../reference/rust.md): every name, sorted by purpose.
- Examples: the [starter](../../../sdk/rust/examples/starter), a [thermal test](../../../sdk/rust/examples/thermal.rs) and a
  [client](../../../sdk/rust/examples/execution.rs).
