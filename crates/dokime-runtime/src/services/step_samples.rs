/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Samples Belong to the Step They Were Taken In

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{error::Error, num::NonZeroUsize, sync::Arc, time::Duration};

// Third Party Imports
use async_trait::async_trait;
use harmos_runtime::clock::{Clock, Controller};
use tokio::sync::Notify;

// Local Imports
use crate::{ControlledClock, HostSettings, PlacementSettings, SchedulerClock, clock::SchedulerSource, services};
use dokime::plugin::{Observer, ObserverType, Schedule, State};
use dokime::templates::{Context, Step, Template};
use dokime::{Plugin, Suite, Termination, operations};
use dokime_operations::host::ClientSettings;
use dokime_test_support::credentials;

/* === Constants === */

const SECOND: i64 = 1_000_000_000;

/// Far Longer Than Either Step, So Only a Step's Own Marks Can Store Its Samples in Time.
const WINDOW: Duration = Duration::from_secs(60);

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Clone)]
struct ManualClock {
    source: ControlledClock,
    sampling: Arc<Notify>,
}

#[derive(dokime::Stream)]
#[dokime(package = "step_fixture", identifier = "readings", label = "Readings")]
struct Reading {
    #[dokime(label = "Value")]
    value: u64,
}

#[derive(Default)]
struct Meter;

#[derive(Default)]
struct Gate {
    entered: Notify,
    release: Notify,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

#[async_trait]
impl SchedulerClock for ManualClock {
    fn now_ns(&self) -> i64 {
        self.source.now_ns()
    }
    async fn wait_until(&self, at_ns: i64) -> crate::Result<()> {
        self.source.wait_until(at_ns).await
    }
    async fn reached(&self, at_ns: i64) {
        // The Observer Waits for the End of Its Window.
        if at_ns >= (WINDOW.as_secs() as i64 - 1) * SECOND {
            self.sampling.notify_one();
        }
        self.source.reached(at_ns).await;
    }
    fn execution_clock(&self) -> (Clock, Option<Controller>) {
        (Clock::with_clock(SchedulerSource::new(Arc::new(self.clone()))), None)
    }
}

impl Schedule for Meter {}
impl Observer for Meter {
    type Streams = Reading;

    async fn sample(&mut self, _: &operations::Context) -> dokime::Result<Reading> {
        Ok(Reading { value: 42 })
    }
}

/* === Public Functions === */

/* === Private Functions === */

/// Report the Step's Start and Hold It Open Until the Test Releases It.
async fn hold(context: &Context) -> dokime::Result<()> {
    let gate = context.plugin::<Arc<Gate>>()?;
    gate.entered.notify_one();
    gate.release.notified().await;
    Ok(())
}

/* === Tests === */

#[test]
fn each_step_holds_the_samples_taken_until_its_end() -> Result<(), Box<dyn Error>> {
    credentials::run(Box::pin(async {
        // Start a Real Host With a Manually Advanced Execution Clock.
        let root = credentials::tempdir()?;
        let clock = ManualClock {
            source: ControlledClock::manual(0),
            sampling: Arc::new(Notify::new()),
        };
        let settings = HostSettings {
            installation: None,
            placement: PlacementSettings {
                reconnect_delay: Duration::from_secs(1),
                stream_window: NonZeroUsize::new(8).unwrap(),
                interval_window: WINDOW,
                interval_lag: crate::INTERVAL_LAG,
                message_bytes: NonZeroUsize::new(4 * 1024 * 1024).unwrap(),
                plugin_load: crate::PLUGIN_LOAD,
            },
            storage: dokime_storage::storage_defaults(),
            clock: Arc::new(clock.clone()),
            capture: crate::CaptureSettings::default(),
            credentials: credentials::namespace(),
        };
        let policies = ClientSettings {
            read_timeout: crate::PLUGINS_TIMEOUT,
            mutation_timeout: crate::PLUGINS_TIMEOUT,
            watch_timeout: harmos_protocol::policy::UNBOUNDED,
            max_cases: 1000,
            page_items: 50,
            stream_buffer: 8,
            message_bytes: 4 * 1024 * 1024,
        };
        let server = services::serve("127.0.0.1:0".parse()?, root.path(), settings, policies).await?;
        let client = dokime::client::connect_with(dokime::client::ConnectionSettings {
            target: Some(format!("http://{}", server.endpoint())),
            ..Default::default()
        })
        .await?;

        // Register Two Held Steps Beside an Observer Sampling Every Second.
        let gate = Arc::new(Gate::default());
        let held = |label: &str, identifier: &str| Step {
            identifier: identifier.into(),
            ..Step::new(label, hold)
        };
        let template = Template {
            identifier: "hold".into(),
            label: "Hold".into(),
            observers: vec![ObserverType::of::<Meter>()],
            steps: vec![held("First", "first"), held("Second", "second")],
            ..Template::of::<()>()
        };
        let plugin = Plugin {
            identifier: "step_fixture".into(),
            state: State::new(gate.clone()),
            suites: vec![Suite {
                identifier: "step_fixture.suite".into(),
                label: "Holds".into(),
                templates: vec![template],
                ..Suite::of::<()>()
            }],
            ..Plugin::of::<()>("1.0.0")
        };
        let registered = client.plugins().register(plugin).await?;
        let cases = client.cases().create::<()>([()]).await?;
        let cycle = client.cycle("Holds").await?;
        let execution = cycle.execution(&cases[0]).await?.identifier().to_owned();

        // End the First Step at Three Seconds and the Second at Five, Both Inside the First Window.
        let run = server.host.start_execution(&execution, "").await?;
        clock.sampling.notified().await;
        for end in [3, 5] {
            gate.entered.notified().await;
            clock.wait_until(end * SECOND).await?;
            gate.release.notify_one();
        }
        let result = run.wait().await?;
        assert_eq!(result.executions[0].execution.termination, Termination::Completed as i32);

        // Each Step Holds Exactly the Samples Taken While It Ran.
        let store = &server.host.store;
        let frontier = store.cut(&execution)?.frontier;
        let mut seconds = Vec::new();
        for step in ["step_fixture.suite.hold.first", "step_fixture.suite.hold.second"] {
            let (after, through) = store.step_range(&execution, step, frontier)?;
            let samples = store.sample_page(&execution, "step_fixture.readings", after, through, NonZeroUsize::new(100).unwrap())?;
            seconds.push(samples.iter().map(|sample| sample.source_ns / SECOND).collect::<Vec<_>>());
        }
        assert_eq!(seconds, [vec![1, 2, 3], vec![4, 5]]);

        // Release Only the Listener and Host This Test Owns.
        registered.unregister().await?;
        client.close().await?;
        server.close().await?;
        Ok(())
    }))
}
