/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Revisioned Resources and Storage Admission

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::num::NonZeroUsize;

// Local Imports
use dokime_protocol::host::ExecutionOutcome;
use dokime_protocol::host::ExecutionsDeleteResponse;
use dokime_protocol::model::Import;
use dokime_protocol::model::Origin;
use dokime_protocol::model::Termination;
use dokime_protocol::model::origin;
use dokime_storage::{Evidence, Execution, Result, Store};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */

#[tokio::test(flavor = "multi_thread")]
async fn issued_positions_and_original_append_receipts_survive_restart() -> Result<()> {
    // Create Two Histories and Append One Idempotent Record.
    let root = tempfile::tempdir()?;
    let (store, attached) = Store::open_attached(root.path()).await?;
    for id in ["first", "second"] {
        store.create(&Execution {
            identifier: id.into(),
            cycle: "cycle".into(),
            origin: Some(Origin {
                kind: Some(origin::Kind::Import(Import::default())),
            }),
            ..Default::default()
        })?;
    }
    let evidence = Evidence {
        kind: "log".into(),
        payload: vec![7],
        ..Default::default()
    };
    let original = store.append_requested("first", "append", "request", &[1], evidence.clone()).await?;
    let cut = store.evidence_position(None)?;
    assert_eq!(store.append_requested("first", "append", "request", &[1], evidence.clone()).await?, original);
    assert!(store.append_requested("first", "append", "request", &[2], evidence).await.is_err());
    let mut future = cut.clone();
    future.sequence += 1;
    assert!(store.evidence_position(Some(&future)).is_err());
    drop(store);
    attached.close().await?;

    // Reopen and Follow a Different Execution Without Reinterpreting the Cut.
    let (store, _attached) = Store::open_attached(root.path()).await?;
    assert_eq!(store.evidence_position(Some(&cut))?, cut);
    store
        .append(
            "second",
            Evidence {
                kind: "log".into(),
                payload: vec![9],
                ..Default::default()
            },
        )
        .await?;
    let current = store.evidence_position(None)?;
    assert!(current.sequence > cut.sequence);
    assert_eq!(
        store
            .evidence_entries(dokime_storage::EvidenceOwner::Cycle("cycle"), 0, cut.sequence, NonZeroUsize::new(10).unwrap(), false, true)?
            .len(),
        1
    );

    // Deleting Sealed Evidence Explicitly Invalidates a Returned Global Cut.
    store.close("first", Termination::Completed, ExecutionOutcome::default()).await?;
    store.seal("first", Default::default())?;
    let seal = store.cut("first")?.seal;
    store.delete_sealed_execution("delete", "first", &seal, &ExecutionsDeleteResponse::default())?;
    assert!(store.evidence_position(Some(&cut)).is_err());
    let replacement = store.evidence_position(None)?;
    assert_ne!(replacement.history, cut.history);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn reads_stay_live_while_a_write_waits_on_the_shared_database() -> Result<()> {
    // Hold the Database Write Lock the Way the Native Backend's Writer Does.
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    let execution = |id: &str| Execution {
        identifier: id.into(),
        cycle: "cycle".into(),
        origin: Some(Origin {
            kind: Some(origin::Kind::Import(Import::default())),
        }),
        ..Default::default()
    };
    store.create(&execution("first"))?;
    let other = rusqlite::Connection::open(root.path().join("evidence/storage.sqlite3"))
        .map_err(|error| dokime_storage::Error::Invalid(error.to_string()))?;
    other.execute_batch("BEGIN IMMEDIATE").map_err(|error| dokime_storage::Error::Invalid(error.to_string()))?;

    // A Store Write Now Waits for the Lock; Reads Must Not Queue Behind It.
    std::thread::scope(|scope| -> Result<()> {
        let writer = scope.spawn(|| store.create(&execution("second")));
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!writer.is_finished());
        let started = std::time::Instant::now();
        assert_eq!(store.identifiers()?, vec!["first".to_owned()]);
        store.evidence_position(None)?;
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        other.execute_batch("COMMIT").map_err(|error| dokime_storage::Error::Invalid(error.to_string()))?;
        writer.join().unwrap()
    })?;
    assert_eq!(store.identifiers()?.len(), 2);
    Ok(())
}
