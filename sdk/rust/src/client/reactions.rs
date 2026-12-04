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
type Feeder = Box<dyn FnOnce(mpsc::Sender<Event>) -> Pin<Box<dyn Future<Output = Result<()>> + Send>> + Send>;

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
    failures: Arc<Mutex<Vec<Error>>>,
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
        let (execution, name): (String, Arc<str>) = (self.identifier().into(), format!("{} on {selector}", type_name::<H>()).into());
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
                // A Follow That Ends Early Breaks seal()'s Promise, So seal() Returns Its Failure; the Log Reaches Callers That Never Seal.
                let fed: Result<()> = fed.await;
                if let Err(error) = &fed {
                    log(&format!("Execution {execution}: Follow for Handler {name} Ended: {error}"));
                }
                fed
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

    /// Wait Until Every Follow Ended and Each Row Was Handled, Then Return the First Follow Failure.
    pub async fn settle(&self) -> Result<()> {
        let worker = lock(&self.state).worker.take();
        if let Some(worker) = worker {
            worker.await.map_err(|error| Error::Invalid(format!("React to Evidence: Inspect the Handler Task: {error}")))?;
        }
        let failures = lock(&self.state).failures.clone();
        let failure = lock(&failures).drain(..).next();
        failure.map_or(Ok(()), Err)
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
            state.worker = Some(work(execution.identifier().to_owned(), queue, state.worker.take()));
            events
        }
    };
    let failures = state.failures.clone();
    execution.client.spawn_follow(async move {
        if let Err(error) = feeder(events).await {
            lock(&failures).push(error);
        }
    });
}

// One Blocking Task Runs Every Handler in Arrival Order, So Handlers May Hold Non-Send State or Block.
fn work(execution: String, mut queue: mpsc::Receiver<Event>, previous: Option<JoinHandle<()>>) -> JoinHandle<()> {
    let runtime = Handle::current();
    task::spawn_blocking(move || {
        // A Worker Started After the Previous One Ran Dry Handles Its Rows After the Previous One's.
        if let Some(previous) = previous {
            let _ = runtime.block_on(previous);
        }
        while let Some(event) = queue.blocking_recv() {
            let failure = match panic::catch_unwind(AssertUnwindSafe(|| runtime.block_on((event.handle)()))) {
                Ok(Ok(())) => continue,
                Ok(Err(error)) => error.to_string(),
                Err(panic) => panic
                    .downcast_ref::<&str>()
                    .map(|value| value.to_string())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_default(),
            };
            log(&format!("Execution {execution}: Handler {} Failed: {failure}", event.handler));
        }
    })
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/* === Tests === */
