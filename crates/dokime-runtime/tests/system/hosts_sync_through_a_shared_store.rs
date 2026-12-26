/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Shared Store Sync Story

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::error::Error;
use std::future::Future;
use std::time::Duration;

// Third Party Imports

// Local Imports
use dokime_protocol::host::backend::SyncState;
use dokime_protocol::host::{CycleWritable, ExecutionWritable, SyncSettings};
use dokime_runtime::{Host, PluginProcess};
use dokime_storage::ExecutionState;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/// Wait Until `ready` Holds, Checking Again Each Tenth of a Second.
async fn eventually<F: Future<Output = Result<bool, Box<dyn Error>>>>(mut ready: impl FnMut() -> F) -> Result<(), Box<dyn Error>> {
    while !ready().await? {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(())
}

/* === Tests === */

#[test]
fn hosts_sync_sealed_executions_and_shared_records_through_a_shared_store() -> Result<(), Box<dyn Error>> {
    super::support::run(Box::pin(async {
        tokio::time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            // Two Testers Each Reach the Same Folder Store Through Their Own Plugin
            let shared = super::support::tempdir()?;
            let environment = [("DOKIME_SYNC_FIXTURE_ROOT".to_owned(), shared.path().display().to_string())];
            let settings = super::support::settings();
            let (first, second) = (super::support::tempdir()?, super::support::tempdir()?);
            let bench = Host::open(first.path(), settings.clone(), super::support::service_settings()).await?;
            let desk = Host::open(second.path(), settings.clone(), super::support::service_settings()).await?;
            let mut stores = Vec::new();
            for host in [&bench, &desk] {
                let store =
                    PluginProcess::start_with_environment(&super::support::ping_fixture()?, true, &settings.placement, &environment)
                        .await?;
                let entry = host.add_remote("store", store.endpoint()).await?;
                eventually(|| async {
                    Ok(host.sync_status()?.stores.iter().any(|store| store.plugin == entry && store.label == "Shared Folder"))
                })
                .await?;
                stores.push((store, entry));
            }

            // The Bench Seals an Execution
            let runner = bench.add_managed("execution", &super::support::execution_fixture()?, &[]).await?;
            let origin = bench.materialize(&runner, "execution.execution.capture", super::support::parameters(21.0, 0, true)).await?;
            let cycle = bench.start_cycle(vec![origin], "").await?;
            let cycle_id = cycle.identifier.clone();
            let execution = cycle.executions[0].clone();
            let prompt = bench.next_prompt(&execution).await?;
            let labelled = ExecutionWritable {
                label: "Checked at the Bench".into(),
                ..bench.execution_detail(&execution).await?.value.unwrap()
            };
            bench.edit_execution(&execution, labelled.clone()).await?;
            super::support::answer(&bench, &execution, prompt)?;
            cycle.wait().await?;
            let sealed = bench.execution(&execution)?;

            // The Desk Is Running an Execution of Its Own, Waiting at a Prompt
            let tester = desk.add_managed("execution", &super::support::execution_fixture()?, &[]).await?;
            let origin = desk.materialize(&tester, "execution.execution.capture", super::support::parameters(7.0, 0, true)).await?;
            let running = desk.start_cycle(vec![origin], "").await?;
            let own = running.executions[0].clone();
            let prompt = desk.next_prompt(&own).await?;

            // Turning Sync On at Both Shares the Bench's Run, but the Desk Imports Nothing While Its Own Runs
            for (host, (_, entry)) in [&bench, &desk].into_iter().zip(&stores) {
                host.configure_sync(SyncSettings { plugin: entry.clone(), interval_ms: 1000 }).await?;
            }
            eventually(|| async { Ok(bench.sync_status()?.pushed == 1) }).await?;
            tokio::time::sleep(Duration::from_millis(2500)).await;
            assert!(!desk.executions()?.contains(&execution), "imports wait while an execution runs");
            assert_eq!(desk.sync_status()?.pulled, 0);

            // Once the Desk's Run Seals, Each Host Imports the Other's
            super::support::answer(&desk, &own, prompt)?;
            running.wait().await?;
            eventually(|| async { Ok(desk.executions()?.contains(&execution)) }).await?;
            eventually(|| async { Ok(desk.execution(&execution)?.state == ExecutionState::Sealed) }).await?;
            let copy = desk.execution(&execution)?;
            assert_eq!(copy.execution.outcome, sealed.execution.outcome);
            assert_eq!(copy.execution.provenance.expect("synced executions record where they ran").seal, sealed.seal);
            assert!(
                !sealed.execution.operator.is_empty() && !sealed.execution.machine.is_empty(),
                "runs record the signed-in user and computer"
            );
            assert_eq!((&copy.execution.operator, &copy.execution.machine), (&sealed.execution.operator, &sealed.execution.machine));
            eventually(|| async { Ok(desk.sync_status()?.pulled == 1 && bench.sync_status()?.pulled == 1) }).await?;

            // An Import Is Never Shared Again, and Each Host Writes Only Its Own Folder
            tokio::time::sleep(Duration::from_millis(2500)).await;
            assert_eq!((desk.sync_status()?.pushed, bench.sync_status()?.pushed), (1, 1), "each host shares only its own run");
            // A Round May Be Running at Any Moment; Between Rounds the Desk Rests Idle, Never Failed
            eventually(|| async { Ok(desk.sync_status()?.state == SyncState::Idle as i32) }).await?;
            let folders = std::fs::read_dir(shared.path())?.map(|entry| entry.map(|entry| entry.path())).collect::<Result<Vec<_>, _>>()?;
            assert_eq!(folders.len(), 2, "one folder per host");
            for (ran, other) in [(&execution, &own), (&own, &execution)] {
                let folder =
                    folders.iter().find(|folder| folder.join("executions").join(format!("{ran}.zip")).is_file()).ok_or("Share Each Run")?;
                assert!(folder.join("ledger.binpb").is_file());
                assert!(!folder.join("executions").join(format!("{other}.zip")).exists(), "a host never shares an import");
            }

            // The Bench's Cycle Follows Its Execution, and Edits Made on Either Host Reach the Other
            let created = bench.cycle(&cycle_id).await?.cycle.and_then(|cycle| cycle.created_at);
            eventually(|| async {
                Ok(desk.cycle(&cycle_id).await.is_ok_and(|read| read.cycle.and_then(|cycle| cycle.created_at) == created))
            })
            .await?;
            let renamed = CycleWritable {
                label: "Bench Run".into(),
                archived: true,
                ..bench.cycle(&cycle_id).await?.value.unwrap_or_default()
            };
            bench.edit_cycle(&cycle_id, renamed.clone()).await?;
            eventually(|| async {
                let read = desk.cycle(&cycle_id).await?.value.unwrap_or_default();
                Ok(read.label == renamed.label && read.archived)
            })
            .await?;
            // A Label Accepted While Open Merges Into the Sealed Copy. A Local Rename There Fails.
            eventually(|| async { Ok(desk.execution_detail(&execution).await?.value == Some(labelled.clone())) }).await?;
            let mut value = labelled;
            value.label = "Checked at the Desk".into();
            assert!(desk.edit_execution(&execution, value).await.unwrap_err().to_string().contains("Execution Is Sealed"));
            for archived in [true, false] {
                let mut value = desk.execution_detail(&execution).await?.value.unwrap();
                value.archived = archived;
                desk.edit_execution(&execution, value.clone()).await?;
                eventually(|| async { Ok(bench.execution_detail(&execution).await?.value.as_ref() == Some(&value)) }).await?;
            }

            // A Note on the Cycle Reaches the Other Host, and Sealing It on One Seals It on Both
            let note = desk.note_cycle(&cycle_id, "Fixture reseated between runs").await?;
            eventually(|| async {
                Ok(bench.note(&note.note_id).await.is_ok_and(|read| read.note.is_some_and(|read| read.message == note.message)))
            })
            .await?;
            bench.seal_cycle(&cycle_id).await?;
            eventually(|| async { Ok(desk.cycle(&cycle_id).await?.cycle.is_some_and(|cycle| cycle.sealed)) }).await?;

            desk.shutdown().await?;
            bench.shutdown().await?;
            for (mut store, _) in stores {
                store.close().await?;
            }
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}
