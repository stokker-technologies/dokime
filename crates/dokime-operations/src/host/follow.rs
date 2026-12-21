/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Paced List Watches

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use harmos_protocol::model::Failure;
use tokio::sync::{mpsc, watch};
use tokio::time::{self, Instant};
use tokio_stream::wrappers::ReceiverStream;

// Local Imports
use crate::Result;
use crate::host::{Context, Output};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/// The Changes That Can Alter What a Watch Lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wakes {
    /// Lifecycle Changes Only, Such as Created and Closed Artifacts.
    Runtime,
    /// Lifecycle Changes and Committed Evidence.
    Evidence,
    /// Lifecycle, Evidence and Saved Samples Read by Document Expressions.
    Samples,
}

/* === Traits === */

/// A List a Watch Follows: Each Pass Reads Every Page at One Cut, Then Waits for a Change It Can See.
pub(crate) trait Followed: Send + 'static {
    type Page: Send;
    type Frame: Send + 'static;
    const ID: &'static str;
    const WAKES: Wakes;
    fn read(&self, context: &Context) -> impl Future<Output = Result<Self::Page>> + Send;
    /// The Frame a Page Sends; True When Another Page of This Pass Follows, With the Selection Moved to It.
    fn frame(&mut self, page: Self::Page, opening: bool) -> (Self::Frame, bool);
    /// Start the Next Pass From Its First Page at the Latest Cut.
    fn restart(&mut self);
    fn resync(failure: Failure) -> Self::Frame;
    /// True Once Nothing Can Change What the Watch Lists, Such as After Its Execution Closed.
    fn finished(&self, _context: &Context) -> impl Future<Output = bool> + Send {
        std::future::ready(false)
    }
}

/* === Implementations === */

/* === Public Functions === */

/// Send the List, Then Read It Again After Each Change. The First Change After a Quiet Spell Is Read at Once; Changes
/// Arriving Within the Refresh Interval of the Last Pass Join One Pass, So a Burst of Logs or Samples Costs One Read.
pub(crate) async fn follow<F: Followed>(context: &Context, mut followed: F) -> Result<Output<F::Frame>> {
    let mut storage = match F::WAKES {
        Wakes::Runtime | Wakes::Samples => None,
        Wakes::Evidence => Some(context.host.store().subscribe_evidence()),
    };
    let mut samples = (F::WAKES == Wakes::Samples).then(|| context.host.store().tally());
    let mut runtime = context.host.changes();
    // A Seal During a Paged Read Still Needs a Final Pass.
    let mut finished = followed.finished(context).await;
    let first = followed.read(context).await?;
    let interval = context.host.store().storage_settings().previews.refresh_interval;
    let context = context.clone();
    let (sender, output) = mpsc::channel(context.settings.stream_buffer);
    tokio::spawn(async move {
        let mut page = first;
        let mut opening = true;
        let mut started = Instant::now();
        loop {
            let (frame, more) = followed.frame(page, opening);
            if sender.send(Ok(frame)).await.is_err() {
                return;
            }
            if !more {
                if context.host.shutting_down() || finished {
                    return;
                }
                tokio::select! {
                    _ = sender.closed() => return,
                    changed = changed(storage.as_mut()) => if changed.is_err() { return },
                    changed = changed(samples.as_mut()) => if changed.is_err() { return },
                    changed = runtime.changed() => if changed.is_err() { return },
                }
                tokio::select! {
                    _ = sender.closed() => return,
                    () = time::sleep_until(started + interval) => {},
                }
                // The Pass Below Reads Every Change Seen So Far.
                if let Some(storage) = storage.as_mut() {
                    storage.borrow_and_update();
                }
                if let Some(samples) = samples.as_mut() {
                    samples.borrow_and_update();
                }
                runtime.borrow_and_update();
                opening = false;
                followed.restart();
                finished = followed.finished(&context).await;
                started = Instant::now();
            }
            page = match followed.read(&context).await {
                Ok(page) => page,
                Err(error) => {
                    let failure = Failure {
                        code: "resync_required".into(),
                        message: format!("{}: {error}", F::ID),
                        ..Default::default()
                    };
                    let _ = sender.send(Ok(F::resync(failure))).await;
                    return;
                }
            };
        }
    });
    Ok(ReceiverStream::new(output))
}

/* === Private Functions === */

async fn changed<T>(storage: Option<&mut watch::Receiver<T>>) -> std::result::Result<(), watch::error::RecvError> {
    match storage {
        Some(storage) => storage.changed().await,
        None => std::future::pending().await,
    }
}

/* === Tests === */
