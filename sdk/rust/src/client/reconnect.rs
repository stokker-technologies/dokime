/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Reopens and Retries Within the Connection's Reconnect Window

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{future::Future, time::Duration};

// Third Party Imports
use harmos_protocol::model::Failure;
use prost::Message;
use tokio::time::{Instant, sleep};
use tonic::{Code, Status};

// Local Imports
use crate::{Classification, Error, Result};

/* === Constants === */

// Reopens After a Dropped Connection Wait Twice as Long Each Time, From the First Delay Up to the Last.
const BACKOFF_FIRST: Duration = Duration::from_millis(100);
const BACKOFF_LAST: Duration = Duration::from_secs(5);

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Back Off Between Reopens or Attempts While the Host Is Unreachable; Every Received Frame Opens a Fresh Window.
pub(super) struct Reconnect {
    action: &'static str,
    window: Duration,
    dropped_at: Option<Instant>,
    delay: Duration,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Reconnect {
    pub fn new(action: &'static str, window: Duration) -> Self {
        Self {
            action,
            window,
            dropped_at: None,
            delay: BACKOFF_FIRST,
        }
    }

    pub fn received(&mut self) {
        self.dropped_at = None;
        self.delay = BACKOFF_FIRST;
    }

    /// Reopen at Once After the Host's Watch Deadline; Back Off While the Connection Is Down; Fail on Every Other Answer.
    pub async fn reopen(&mut self, status: Status) -> Result<()> {
        if status.code() == Code::DeadlineExceeded {
            return Ok(());
        }
        if !dropped(&status) {
            return Err(status.into());
        }
        let Some(delay) = self.pause(Instant::now()) else {
            return Err(Failure {
                classification: Classification::Transient as i32,
                code: "UNAVAILABLE".into(),
                message: format!("The Host Stayed Unreachable for {} s", self.window.as_secs_f64()),
                action: "Check the Host and the Network, Then Watch or Follow Again".into(),
                operation: self.action.into(),
                diagnostics: status.message().into(),
                ..Default::default()
            }
            .into());
        };
        sleep(delay).await;
        Ok(())
    }

    // The Next Delay, or None Once the Connection Stayed Down for the Whole Window.
    fn pause(&mut self, now: Instant) -> Option<Duration> {
        let dropped_at = *self.dropped_at.get_or_insert(now);
        let remaining = self.window.checked_sub(now - dropped_at).filter(|remaining| !remaining.is_zero())?;
        let delay = self.delay.min(remaining);
        self.delay = (self.delay * 2).min(BACKOFF_LAST);
        Some(delay)
    }
}

/* === Public Functions === */

/// Repeat a Closing Call While the Host Answers Transiently, Cancelled or Timed Out, Within the Reconnect Window.
/// The Host Gives the Latter Two While It Still Freezes a Sealed Report or Archive and Answers the Repeat Once Done;
/// Every Attempt Carries the Same Request Identity, So a Replayed Mutation Returns Its Original Receipt.
pub(super) async fn settle<T, F: Future<Output = Result<T>>>(
    action: &'static str, window: Duration, mut attempt: impl FnMut() -> F,
) -> Result<T> {
    let mut reconnect = Reconnect::new(action, window);
    loop {
        let error = match attempt().await {
            Err(error) if settling(&error) => error,
            done => return done,
        };
        let Some(delay) = reconnect.pause(Instant::now()) else {
            return Err(error);
        };
        sleep(delay).await;
    }
}

/* === Private Functions === */

// A Watch Lost Its Connection: Unreachable or Closed While Connecting, or Severed Mid-Stream Without a Host Status.
fn dropped(status: &Status) -> bool {
    matches!(status.code(), Code::Unavailable | Code::Cancelled | Code::Unknown) && classification(status) != Classification::Permanent
}

fn settling(error: &Error) -> bool {
    let classification = match error {
        Error::Transport(status) => classification(status),
        Error::Failure(failure) => failure.classification(),
        _ => return false,
    };
    matches!(classification, Classification::Transient | Classification::Cancelled | Classification::TimedOut)
}

// A Carried Failure Keeps Its Classification; Otherwise the gRPC Code Maps as the Python Client Maps It.
fn classification(status: &Status) -> Classification {
    if let Ok(failure) = Failure::decode(status.details())
        && failure.classification != Classification::Unspecified as i32
    {
        return failure.classification();
    }
    match status.code() {
        Code::Cancelled => Classification::Cancelled,
        Code::DeadlineExceeded => Classification::TimedOut,
        Code::Unavailable | Code::Unknown => Classification::Transient,
        Code::Aborted | Code::FailedPrecondition | Code::PermissionDenied | Code::Unauthenticated => Classification::Refused,
        _ => Classification::Permanent,
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::time::Instant;
    use tonic::{Code, Status};

    use super::{Reconnect, dropped, settling};
    use crate::Error;

    #[test]
    fn delays_double_up_to_the_cap_and_end_with_the_window_until_a_frame_arrives() {
        let start = Instant::now();
        let mut reconnect = Reconnect::new("fixture", Duration::from_secs(10));
        let delays = (0..8).map(|_| reconnect.pause(start).unwrap().as_millis()).collect::<Vec<_>>();
        assert_eq!(delays, [100, 200, 400, 800, 1600, 3200, 5000, 5000]);
        assert_eq!(reconnect.pause(start + Duration::from_secs(9)), Some(Duration::from_secs(1)));
        assert_eq!(reconnect.pause(start + Duration::from_secs(10)), None);
        reconnect.received();
        assert_eq!(reconnect.pause(start + Duration::from_secs(10)), Some(Duration::from_millis(100)));
    }

    #[test]
    fn drops_reopen_and_closing_calls_repeat_only_unsettled_answers() {
        assert!(dropped(&Status::unavailable("refused")) && dropped(&Status::cancelled("closed")) && dropped(&Status::unknown("severed")));
        assert!(!dropped(&Status::internal("failed")) && !dropped(&Status::failed_precondition("refused")));
        for code in [Code::Unavailable, Code::Cancelled, Code::DeadlineExceeded] {
            assert!(settling(&Error::Transport(Status::new(code, "settling"))));
        }
        assert!(!settling(&Error::Transport(Status::failed_precondition("refused"))));
        assert!(!settling(&Error::Invalid("invalid".into())));
    }
}
