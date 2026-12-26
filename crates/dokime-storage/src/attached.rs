/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// A Store With Its Own Started Storage Writer
//
// The host composes the storage writer inside its runtime. Tools and tests that use a store without a runtime open
// one here: the backend, a storage manager over it and the manager's worker, stopped when the handle closes.

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

// Third Party Imports
use harmos_storage::execution::Execution;
use harmos_storage::{
    StorageBackend, StorageFilesystemSettings, StorageFuture, StorageManager, StoragePolicy, StorageRequestSettings,
    StorageResponseSettings, StorageSettings, StorageWork, WorkerOwner,
};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

// Local Imports
use crate::{Backend, BackendLease, Error, Result, StorageSettings as StoreSettings, Store, persisted, storage_defaults};

/* === Constants === */

/// Requests the Writer Admits at Once; Ample for One Tool or Test.
const CAPACITY: NonZeroUsize = NonZeroUsize::new(64).unwrap();

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// A Store's Started Storage Writer; Closing It Saves Admitted Writes and Stops the Worker.
pub struct Attached {
    storage: StorageManager,
    lease: BackendLease,
    backend: Arc<dyn StorageBackend>,
}

struct Worker(Mutex<Option<JoinHandle<harmos_storage::Result<()>>>>);

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    /// Open a Store and Attach It to Its Own Started Storage Writer.
    pub async fn open_attached(root: &Path) -> Result<(Self, Attached)> {
        Self::open_attached_with(root, storage_defaults()).await
    }
    pub async fn open_attached_with(root: &Path, settings: StoreSettings) -> Result<(Self, Attached)> {
        let store = Self::open_with(root, settings)?;
        let catalog = persisted::catalog();
        let (backends, lease) = Backend::open_with_execution(&store, catalog.clone(), Execution::default())?;
        let backend = backends.primary.clone();
        let storage = StorageManager::with_catalog(
            catalog,
            backends,
            StorageSettings {
                transfer: Default::default(),
                policy: StoragePolicy {
                    flush_interval: settings.write_flush_interval,
                    flush_bytes: settings.write_flush_bytes,
                    ..StoragePolicy::default()
                },
                request: StorageRequestSettings {
                    max_file_productions: CAPACITY,
                    max_mutation_receipts: CAPACITY,
                    max_pending_queries: CAPACITY,
                    max_active_queries: CAPACITY,
                    max_pending_write_batches: CAPACITY,
                    max_active_file_operations: CAPACITY,
                    max_pending_write_bytes: settings.pending_bytes,
                },
                response: StorageResponseSettings {
                    batch_rows: CAPACITY,
                    batch_bytes: settings.pending_bytes,
                },
                filesystem: StorageFilesystemSettings {
                    poll_interval: Duration::from_millis(100),
                    max_entries: CAPACITY,
                    event_capacity: CAPACITY,
                },
            },
        )?;
        storage
            .start_with(Arc::new(()), |mut worker| {
                let task = tokio::spawn(async move {
                    worker.run().await?;
                    worker.cleanup().await
                });
                Ok(Box::new(Worker(Mutex::new(Some(task)))))
            })
            .await?;
        store.attach(&storage).await?;
        Ok((store, Attached { storage, lease, backend }))
    }
}

impl Attached {
    pub fn storage(&self) -> &StorageManager {
        &self.storage
    }
    /// The Backend's Work So Far, Such as the Stored Chunks Reads Decoded.
    pub async fn work(&self) -> Result<StorageWork> {
        Ok(self.backend.get_work().await?)
    }
    /// Save Every Admitted Write, Stop the Worker and Release the Root.
    pub async fn close(self) -> Result<()> {
        self.storage.close().await?;
        self.lease.close().map_err(Error::from)
    }
}

impl WorkerOwner for Worker {
    fn stop(&self) -> StorageFuture<'_, ()> {
        Box::pin(async move {
            if let Some(task) = self.0.lock().await.take() {
                task.await.map_err(|source| {
                    harmos_storage::Error::backend("Join Storage Worker", harmos_storage::BackendFailure::Permanent, source)
                })??;
            }
            Ok(())
        })
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
