/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Writes Serialized per Key, So Unrelated Requests Never Queue Behind One Another

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

// Third Party Imports
use tokio::sync::OwnedMutexGuard;

// Local Imports

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

type Slots = Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>;

/* === Structs === */

/// One Lock per Key: a Request's Replay Check With the Write It Admits, or One Resource's Revisions.
#[derive(Clone, Default)]
pub(crate) struct Serial(Slots);

/// Holds a Key Until Dropped; the Last Holder Forgets the Key.
pub(crate) struct Held {
    slots: Slots,
    key: String,
    slot: Arc<tokio::sync::Mutex<()>>,
    guard: Option<OwnedMutexGuard<()>>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Serial {
    pub(crate) async fn lock(&self, key: String) -> Held {
        let slot = self.0.lock().unwrap_or_else(PoisonError::into_inner).entry(key.clone()).or_default().clone();
        let guard = slot.clone().lock_owned().await;
        Held {
            slots: self.0.clone(),
            key,
            slot,
            guard: Some(guard),
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        drop(self.guard.take());
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        // The Map and This Holder Are the Only References Once No Other Caller Waits on the Key.
        if Arc::strong_count(&self.slot) == 2 {
            slots.remove(&self.key);
        }
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::Serial;
    use std::time::Duration;

    #[tokio::test]
    async fn keys_serialize_alone_and_are_forgotten_once_released() {
        let serial = Serial::default();
        let first = serial.lock("a".into()).await;
        // Another Key Never Waits on a Held One.
        let other = tokio::time::timeout(Duration::from_secs(1), serial.lock("b".into())).await.expect("unrelated key");
        drop(other);
        // The Same Key Waits Until the Holder Releases It.
        assert!(tokio::time::timeout(Duration::from_millis(20), serial.lock("a".into())).await.is_err());
        drop(first);
        drop(serial.lock("a".into()).await);
        assert!(serial.0.lock().unwrap().is_empty());
    }
}
