/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Stop Ends Execution Waits

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{error::Error, num::NonZeroUsize, sync::Arc, time::Duration};

// Third Party Imports
use async_trait::async_trait;
use harmos_runtime::clock::{Clock, Controller};
use prost::Message;
use tokio::sync::Notify;

// Local Imports
use crate::{ControlledClock, HostSettings, PlacementSettings, SchedulerClock, clock::SchedulerSource, services};
use dokime::plugin::State;
use dokime::templates::{Context, Criterion, Handler, Producer, Step, Template};
use dokime::{Plugin, Row, Stream, Suite, Termination};
use dokime_operations::host::{ClientSettings, reports};
use dokime_protocol::host::{
    CaseStatus, CasesListRequest, CriterionStatus, EvaluatedOutcome, ExecutionOutcome, ExecutionsStepsRequest, ReportSubject,
    ReportsCreateRequest, ResultStatus, StepStatus, evidence::RecordsAppendRequest, execution_outcome, report_subject,
};
use dokime_storage::ExecutionState;
use dokime_test_support::credentials;

/* === Constants === */

const SLEEP: Duration = Duration::from_secs(3 * 60 * 60);

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Clone)]
struct ManualClock {
    source: ControlledClock,
    waiting: Arc<Notify>,
}

#[derive(dokime::Stream)]
#[dokime(package = "wait_fixture", identifier = "readings", label = "Readings")]
struct Reading {
    #[dokime(label = "Value")]
    value: u64,
}

struct Probe {
    sampled: Notify,
    raises: bool,
}

/// What Each Phase Writes Once, Under Its Own Name.
#[derive(dokime::Record)]
#[dokime(package = "wait_fixture")]
struct Mark {
    #[dokime(label = "Value")]
    value: u64,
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
        if at_ns == SLEEP.as_nanos() as i64 {
            self.waiting.notify_one();
        }
        self.source.reached(at_ns).await;
    }
    fn execution_clock(&self) -> (Clock, Option<Controller>) {
        (Clock::with_clock(SchedulerSource::new(Arc::new(self.clone()))), None)
    }
}

/* === Public Functions === */

/* === Private Functions === */

async fn wait(context: &Context) -> dokime::Result<()> {
    let probe = context.plugin::<Probe>()?;
    probe.sampled.notified().await;
    context.record_as(&Mark::named("Before", "before"), Mark { value: 1 }).await?;
    context.sleep(SLEEP).await?;
    let value = context.now().await?.seconds as u64;
    context.record_as(&Mark::named("After", "after"), Mark { value }).await?;
    Ok(())
}

async fn evaluate(context: &Context) -> dokime::Result<bool> {
    context.record_as(&Mark::named("Evaluated", "evaluated"), Mark { value: 1 }).await?;
    if context.plugin::<Probe>()?.raises {
        return Err(dokime::Error::Invalid("Evaluate: Connect the Reference".into()));
    }
    Ok(true)
}

/* === Tests === */

#[test]
fn stop_ends_and_pause_holds_the_run_clock() -> Result<(), Box<dyn Error>> {
    credentials::run(Box::pin(async {
        for action in ["stop", "pause", "complete", "raise"] {
            // Start a Real Host With a Manually Advanced Execution Clock.
            let root = credentials::tempdir()?;
            let clock = ManualClock {
                source: ControlledClock::manual(0),
                waiting: Arc::new(Notify::new()),
            };
            let settings = HostSettings {
                installation: None,
                placement: PlacementSettings {
                    reconnect_delay: Duration::from_secs(1),
                    stream_window: NonZeroUsize::new(8).unwrap(),
                    interval_window: crate::INTERVAL_WINDOW,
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

            // Register Native SDK Handlers, Records and a Deterministic Stream.
            let stream = Producer::new(Reading::stream(), async |context: &Context, publisher| {
                publisher.publish(Reading { value: 42 }).await?;
                context.plugin::<Probe>()?.sampled.notify_one();
                Ok(())
            });
            let template = Template {
                identifier: "wait".into(),
                label: "Wait".into(),
                records: vec![
                    Mark::named("Before", "before").into(),
                    Mark::named("After", "after").into(),
                    Mark::named("Later Result", "later_result").into(),
                    Mark::named("Evaluated", "evaluated").into(),
                    Mark::named("Cleanup", "cleanup").into(),
                ],
                streams: vec![stream.into()],
                steps: vec![
                    Step::new("Wait", wait),
                    Step {
                        identifier: "later".into(),
                        ..Step::new("Later", async |context: &Context| {
                            context.record_as(&Mark::named("Later Result", "later_result"), Mark { value: 1 }).await?;
                            Ok(())
                        })
                    },
                ],
                criteria: vec![Criterion::new("Evaluate", evaluate)],
                cleanup: Some(Handler::new(async |context: &Context| {
                    let value = context.termination().unwrap() as u64;
                    context.record_as(&Mark::named("Cleanup", "cleanup"), Mark { value }).await?;
                    Ok(())
                })),
                ..Template::of::<()>()
            };
            let plugin = Plugin {
                identifier: "wait_fixture".into(),
                state: State::new(Probe {
                    sampled: Notify::new(),
                    raises: action == "raise",
                }),
                suites: vec![Suite {
                    identifier: "wait_fixture.suite".into(),
                    label: "Waits".into(),
                    templates: vec![template],
                    ..Suite::of::<()>()
                }],
                ..Plugin::of::<()>("1.0.0")
            };
            let registered = client.plugins().register(plugin).await?;
            let host = &server.host;
            let cases = client.cases().create::<()>([()]).await?;
            let cycle = client.cycle("Waits").await?;
            let short = cycle.execution(&cases[0]).await?;
            let execution = cycle.execution(&cases[0]).await?;
            let execution = execution.identifier().to_owned();

            // Wait Until the Actual Host Sleep Is Pending, Then Stop It, Pause Through It or Let It Elapse.
            let run = host.start_execution(&execution, "").await?;
            clock.waiting.notified().await;
            // Poll Save Report Between the Short Run's Close and Seal While Its Sibling Sleeps.
            let id = short.identifier();
            host.executions.track(&[id.into()])?;
            let outcome = ExecutionOutcome {
                attribution: Some(execution_outcome::Attribution::Evaluated(EvaluatedOutcome {
                    status: ResultStatus::Passed as i32,
                    ..Default::default()
                })),
            };
            host.store.close(id, Termination::Completed, outcome).await?;
            let request = ReportsCreateRequest {
                subject: Some(ReportSubject {
                    kind: Some(report_subject::Kind::Execution(id.into())),
                }),
                request_id: "download".into(),
            };
            let context = &host.assembly.as_ref().unwrap().context;
            let (report, seal) = tokio::join!(biased; reports::create::handle(context, request), async {
                host.store.seal(id, Default::default())?;
                host.executions.finish_progress(id, None)
            });
            seal?;
            assert!(report?.file.is_some());
            assert_eq!(host.store.cut(id)?.state, ExecutionState::Sealed);
            assert!(host.execution_controls(&execution)?.running);
            let woke = match action {
                "stop" => {
                    host.stop_execution(&execution)?;
                    0
                }
                "pause" => {
                    // Time Passing While Paused Does Not Count: the Sleep Ends One Full Sleep After Resume.
                    host.pause_execution(&execution, true)?;
                    clock.wait_until(SLEEP.as_nanos() as i64).await?;
                    host.pause_execution(&execution, false)?;
                    clock.wait_until(2 * SLEEP.as_nanos() as i64).await?;
                    2 * SLEEP.as_secs()
                }
                _ => {
                    clock.wait_until(SLEEP.as_nanos() as i64).await?;
                    SLEEP.as_secs()
                }
            };
            let result = run.wait().await?;
            let snapshot = &result.executions[0];
            let (termination, criterion, status) = match action {
                "stop" => (Termination::Stopped, CriterionStatus::NotEvaluated, CaseStatus::Stopped),
                "raise" => (Termination::Failed, CriterionStatus::Errored, CaseStatus::Failed),
                _ => (Termination::Completed, CriterionStatus::Passed, CaseStatus::Passed),
            };
            let settled = action != "stop";
            assert_eq!(snapshot.state, ExecutionState::Sealed);
            assert_eq!(snapshot.execution.termination, termination as i32);
            assert_eq!(clock.now_ns() as u64, woke * 1_000_000_000);
            assert_eq!(snapshot.records("wait_fixture.suite.wait.before").len(), 1);
            assert_eq!(snapshot.records("wait_fixture.suite.wait.after").len(), usize::from(settled));
            assert_eq!(snapshot.records("wait_fixture.suite.wait.evaluated").len(), usize::from(settled));
            assert_eq!(snapshot.records("wait_fixture.suite.wait.cleanup").len(), 1);
            assert_eq!(snapshot.records("wait_fixture.suite.wait.later_result").len(), usize::from(settled));
            if settled {
                // Dates Stay Wall Time Across a Pause.
                let after = RecordsAppendRequest::decode(snapshot.records("wait_fixture.suite.wait.after")[0].payload.as_slice())?;
                let after = Mark::decode(after.payload.as_slice())?;
                assert_eq!(after.value, woke);
            }
            // A Criterion Says Whether It Passed, Raised an Error or Was Never Evaluated.
            let request = ExecutionsStepsRequest { name: execution.clone(), at: None };
            let read = dokime_operations::host::executions::steps::handle(context, request).await?;
            if action == "stop" {
                assert_eq!(read.steps[0].status(), StepStatus::Stopped);
                assert_eq!(read.steps[0].detail.as_ref().unwrap().message, "Stopped by the Operator");
                assert_eq!(read.steps[1].status(), StepStatus::Skipped);
            }
            assert_eq!(read.criteria[0].status(), criterion);
            assert_eq!(read.criteria[0].message().contains("Connect the Reference"), action == "raise");
            assert!(!snapshot.samples.is_empty());
            assert!(host.streams_closed(&execution)?);
            let cases = dokime_operations::host::cases::list::handle(
                &host.assembly.as_ref().unwrap().context,
                CasesListRequest {
                    parent: snapshot.execution.cycle.clone(),
                    ..Default::default()
                },
            )
            .await?;
            assert_eq!(cases.cases[0].status, status as i32);

            // Release Only the Listener and Host This Test Owns.
            registered.unregister().await?;
            client.close().await?;
            server.close().await?;
        }
        Ok(())
    }))
}
