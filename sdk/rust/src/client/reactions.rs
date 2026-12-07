/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution Handlers Fed by Follows and Run in Order on One Blocking Task

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    any::type_name,
    future::Future,
    mem,
    panic::{self, AssertUnwindSafe},
    pin::Pin,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
};

// Third Party Imports
use tokio::{
    runtime::Handle,
    sync::mpsc,
    task::{self, JoinHandle},
    time,
};

// Local Imports
use super::Execution;
use super::queries::{Follow, RecordRow, SampleRow, Selector};
use crate::{Error, Payload, Result};

/* === Constants === */

// Rows Waiting for an Execution's Handlers; a Full Backlog Pauses Its Follows, So the Host Holds the Rest.
const BACKLOG: usize = 1024;

/* === Macros === */

/* === Type Aliases === */

type Handling = Pin<Box<dyn Future<Output = Result<()>>>>;
// A Feeder Ends With Its Failure Described, Since Only It Knows Its Handler.
type Feeder = Box<dyn FnOnce(mpsc::Sender<Event>) -> Pin<Box<dyn Future<Output = std::result::Result<(), String>> + Send>> + Send>;

/* === Structs === */

/// A Registered Sample Handler; latest() Hands It Only the Newest Sample Each Time It Is Free.
pub struct SampleReaction {
    latest: Arc<AtomicBool>,
}

#[derive(Default)]
pub(super) struct Reactions {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    pending: Vec<Feeder>,
    started: bool,
    events: Option<mpsc::WeakSender<Event>>,
    worker: Option<JoinHandle<()>>,
    tally: Arc<Mutex<Tally>>,
}

// Rows Taken and Failures Counted Since the Last Settle; a Failure Never Stops the Run.
#[derive(Default)]
struct Tally {
    taken: u64,
    failed: usize,
    first: String,
}

struct Event {
    handler: Arc<str>,
    handle: Box<dyn FnOnce() -> Handling + Send>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Execution {
    /// Handle Every Row in Order Until the Execution Closes, Rows Written Late Included.
    pub fn on_record<T, H>(&self, record: impl Selector<T>, handler: H) -> Result<()>
    where
        T: Payload + Send,
        H: AsyncFn(RecordRow<T>) -> Result<()> + Send + Sync + 'static,
    {
        let record = record.selector();
        self.react(&record, self.records::<T>(record.as_str()).follow(), handler, None)
    }

    /// Handle Every Sample in Order Until the Execution Stops Running.
    pub fn on_sample<T, H>(&self, stream: impl Selector<T>, handler: H) -> Result<SampleReaction>
    where
        T: Payload + Send,
        H: AsyncFn(SampleRow<T>) -> Result<()> + Send + Sync + 'static,
    {
        let (stream, latest) = (stream.selector(), Arc::new(AtomicBool::new(false)));
        self.react(&stream, self.samples::<T>(stream.as_str()).follow_with(latest.clone()), handler, Some(latest.clone()))?;
        Ok(SampleReaction { latest })
    }

    fn react<R, H>(&self, selector: &str, follow: Follow<R>, handler: H, latest: Option<Arc<AtomicBool>>) -> Result<()>
    where
        R: Send + 'static,
        H: AsyncFn(R) -> Result<()> + Send + Sync + 'static,
    {
        self.client.ensure_open()?;
        let (handler, newest) = (Arc::new(handler), Arc::new(Mutex::new(None)));
        let name: Arc<str> = format!("{} on {selector}", type_name::<H>()).into();
        let feeder: Feeder = Box::new(move |events| {
            Box::pin(async move {
                let mut follow = follow;
                let fed = async {
                    while let Some(row) = follow.next().await? {
                        // With latest, Only the Newest Row Waits; the Queued Event Hands Over Whichever Is Newest When It Runs.
                        let row = if latest.as_ref().is_some_and(|latest| latest.load(Ordering::Acquire)) {
                            if lock(&newest).replace(row).is_some() {
                                continue;
                            }
                            None
                        } else {
                            Some(row)
                        };
                        let (handler, newest) = (handler.clone(), newest.clone());
                        let handle = Box::new(move || -> Handling {
                            Box::pin(async move {
                                match row.or_else(|| lock(&newest).take()) {
                                    Some(row) => handler.as_ref()(row).await,
                                    None => Ok(()),
                                }
                            })
                        });
                        let event = Event { handler: name.clone(), handle };
                        events.send(event).await.map_err(|_| Error::Invalid("React to Evidence: Keep the Handler Task Running".into()))?;
                    }
                    Ok(())
                };
                let fed: Result<()> = fed.await;
                fed.map_err(|error| format!("Follow for Handler {name} Ended: {error}"))
            })
        });
        self.reactions.add(self, feeder);
        Ok(())
    }
}

impl SampleReaction {
    pub fn latest(&self) {
        self.latest.store(true, Ordering::Release);
    }
}

impl Reactions {
    fn add(&self, execution: &Execution, feeder: Feeder) {
        let mut state = lock(&self.state);
        if state.started {
            spawn(&mut state, execution, feeder);
        } else {
            state.pending.push(feeder);
        }
    }

    /// Handlers Start When the Execution Runs; Later Registrations Start at Once.
    pub fn start(&self, execution: &Execution) {
        let mut state = lock(&self.state);
        if mem::replace(&mut state.started, true) {
            return;
        }
        for feeder in mem::take(&mut state.pending) {
            spawn(&mut state, execution, feeder);
        }
    }

    /// Wait Until Every Follow Ended and Each Row Was Handled, Then Log the Failures Once and Return Their Count.
    // The Worker Ends Only Once Every Follow Ended and Its Rows Were Handled, So Only the Worker Is Awaited; a Worker That
    // Took No Row for a Whole reconnect_timeout Is Left Running.
    pub async fn settle(&self, execution: &Execution) -> usize {
        let (worker, tally) = {
            let mut state = lock(&self.state);
            (state.worker.take(), state.tally.clone())
        };
        if let Some(mut worker) = worker {
            let mut taken = None;
            loop {
                let progress = lock(&tally).taken;
                if taken.replace(progress) == Some(progress) {
                    fail(&tally, execution.identifier(), "Handlers Handled No Row Within reconnect_timeout".into());
                    lock(&self.state).worker.get_or_insert(worker);
                    break;
                }
                match time::timeout(execution.client.reconnect_timeout, &mut worker).await {
                    Err(_) => continue,
                    Ok(joined) => {
                        if let Err(error) = joined {
                            fail(&tally, execution.identifier(), format!("Handlers Stopped: {error}"));
                        }
                        break;
                    }
                }
            }
        }
        let mut tally = lock(&tally);
        let failed = mem::take(&mut tally.failed);
        if failed > 0 {
            log(&format!("Execution {}: {failed} Handler Failures, the First: {}", execution.identifier(), mem::take(&mut tally.first)));
        }
        failed
    }
}

/* === Public Functions === */

pub(super) fn log(message: &str) {
    tracing::error!("{message}");
}

/* === Private Functions === */

fn spawn(state: &mut State, execution: &Execution, feeder: Feeder) {
    let events = match state.events.as_ref().and_then(mpsc::WeakSender::upgrade) {
        Some(events) => events,
        None => {
            let (events, queue) = mpsc::channel(BACKLOG);
            state.events = Some(events.downgrade());
            state.worker = Some(work(execution.identifier().to_owned(), queue, state.worker.take(), state.tally.clone()));
            events
        }
    };
    let (identifier, tally) = (execution.identifier().to_owned(), state.tally.clone());
    execution.client.spawn_follow(async move {
        if let Err(failure) = feeder(events).await {
            fail(&tally, &identifier, failure);
        }
    });
}

// One Blocking Task Runs Every Handler in Arrival Order, So Handlers May Hold Non-Send State or Block.
fn work(execution: String, mut queue: mpsc::Receiver<Event>, previous: Option<JoinHandle<()>>, tally: Arc<Mutex<Tally>>) -> JoinHandle<()> {
    let runtime = Handle::current();
    task::spawn_blocking(move || {
        // A Worker Started After the Previous One Ran Dry Handles Its Rows After the Previous One's.
        if let Some(previous) = previous {
            let _ = runtime.block_on(previous);
        }
        while let Some(event) = queue.blocking_recv() {
            lock(&tally).taken += 1;
            let failure = match panic::catch_unwind(AssertUnwindSafe(|| runtime.block_on((event.handle)()))) {
                Ok(Ok(())) => continue,
                Ok(Err(error)) => error.to_string(),
                Err(panic) => panic
                    .downcast_ref::<&str>()
                    .map(|value| value.to_string())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_default(),
            };
            fail(&tally, &execution, format!("Handler {} Failed: {failure}", event.handler));
        }
    })
}

// Each Failure Is Logged as It Happens, Reaching Callers That Never Seal; settle() Reports Their Count Once.
fn fail(tally: &Mutex<Tally>, execution: &str, failure: String) {
    log(&format!("Execution {execution}: {failure}"));
    let mut tally = lock(tally);
    tally.failed += 1;
    if tally.first.is_empty() {
        tally.first = failure;
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use tonic::transport::Endpoint;

    use super::{Event, Execution, Feeder, Handling};
    use crate::client::{ClientSettings, ExecutionDetail, ExecutionSummary};
    use crate::{Client, Error, StorageTransferSettings};

    #[tokio::test]
    async fn settle_counts_handler_and_follow_failures_once_without_failing() {
        let settings = ClientSettings::for_storage(StorageTransferSettings::default(), NonZeroUsize::MIN).unwrap();
        let client = Client::from_channel(Endpoint::from_static("http://127.0.0.1:1").connect_lazy(), settings).unwrap();
        let summary = ExecutionSummary {
            execution_id: "execution".into(),
            case_id: "case".into(),
            ..Default::default()
        };
        let detail = ExecutionDetail {
            summary: Some(summary),
            cycle_id: "cycle".into(),
            ..Default::default()
        };
        let execution = Execution::bind(client, detail).unwrap();

        // The Follow Feeds a Handled Row and a Refused One, Then Breaks
        let feeder: Feeder = Box::new(|events| {
            Box::pin(async move {
                for refused in [false, true] {
                    let handle = Box::new(move || -> Handling {
                        Box::pin(async move { if refused { Err(Error::Invalid("Refused".into())) } else { Ok(()) } })
                    });
                    events.send(Event { handler: "fixture".into(), handle }).await.map_err(|_| "Handler Task Ended".to_owned())?;
                }
                Err("Follow for Handler fixture Ended: Dropped".into())
            })
        });
        execution.reactions.add(&execution, feeder);
        execution.reactions.start(&execution);
        assert_eq!(execution.reactions.settle(&execution).await, 2);

        // A Second Settle Reports Nothing Twice
        assert_eq!(execution.reactions.settle(&execution).await, 0);
    }
}
