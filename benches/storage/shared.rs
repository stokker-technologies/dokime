/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// The Shared Harmos Storage Workloads On The Dokime Adapter, Under The Case Names Harmos Measures On Its Reference Adapter.

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

// Third Party Imports
use harmos_storage::bench_support::{self, append, workload};
use harmos_storage::execution::Execution;
use harmos_storage::*;
use tokio::runtime::Runtime;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

// Local Imports
use dokime_storage::{Backend, BackendLease, Store};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Joins The Storage Worker When The Manager Closes.
struct Task(Mutex<Option<JoinHandle<Result<()>>>>);

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl WorkerOwner for Task {
    fn stop(&self) -> StorageFuture<'_, ()> {
        Box::pin(async move {
            if let Some(task) = self.0.lock().await.take() {
                task.await.map_err(|source| Error::OperationFailed {
                    operation: "join storage benchmark worker".into(),
                    source: Arc::new(source),
                })??;
            }
            Ok(())
        })
    }
}

/* === Public Functions === */

/// Two Million Rows Through Ingest, Reads, Projections, Indexes, Objects And Restart Of One Store.
pub(super) fn workload(executor: &Runtime) {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).unwrap();
    let catalog = ObjectCatalog {
        entries: vec![ObjectDefinition::of::<workload::Sample>()],
    };
    let mut lease: Option<BackendLease> = None;
    let mut open = || {
        // A Restart Releases The Previous Owner's Lease Before The Store Opens Again.
        lease.take();
        let (backends, opened) = Backend::open_with_execution(&store, catalog.clone(), Execution::default()).unwrap();
        lease = Some(opened);
        backends.primary
    };
    let first = open();
    let mut shared = workload::Workload::new(workload::ROWS);
    shared.history = first.get_history().clone();
    let mut first = Some(first);
    bench_support::run_with_reopen(executor, &shared, || first.take().unwrap_or_else(&mut open));
}

/// 128 Streams At 1 kHz Appended Through A Started Manager.
pub(super) fn append(executor: &Runtime) {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).unwrap();
    executor.block_on(async {
        let catalog = ObjectCatalog::default();
        let clock = Execution::default();
        let (backends, _lease) = Backend::open_with_execution(&store, catalog.clone(), clock.clone()).unwrap();
        let storage = StorageManager::with_catalog_execution(catalog, backends, settings(), clock).unwrap();
        storage
            .start_with(Arc::new(()), |mut worker| {
                let task = tokio::spawn(async move {
                    worker.run().await?;
                    worker.cleanup().await
                });
                Ok(Box::new(Task(Mutex::new(Some(task)))))
            })
            .await
            .unwrap();
        append::run(&storage).await;
        storage.close().await.unwrap();
    });
}

/* === Private Functions === */

/// The Budgets Harmos Measures Its Reference Adapter With.
fn settings() -> StorageSettings {
    StorageSettings {
        transfer: Default::default(),
        policy: Default::default(),
        filesystem: StorageFilesystemSettings {
            poll_interval: Duration::from_millis(100),
            max_entries: nz(100_000),
            event_capacity: nz(1024),
        },
        request: StorageRequestSettings {
            max_file_productions: nz(256),
            max_mutation_receipts: nz(2048),
            max_pending_queries: nz(64),
            max_active_queries: nz(4),
            max_pending_write_batches: nz(256),
            max_active_file_operations: nz(1),
            max_pending_write_bytes: nz(16 * 1024 * 1024),
        },
        response: StorageResponseSettings {
            batch_rows: nz(1024),
            batch_bytes: nz(64 * 1024),
        },
    }
}

fn nz(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

/* === Tests === */
