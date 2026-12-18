/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution Capability Story

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::error::Error;
use std::io::Cursor;

// Third Party Imports

// Local Imports
use dokime_runtime::Host;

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

#[test]
fn execution_capabilities() -> Result<(), Box<dyn Error>> {
    super::support::run(Box::pin(async {
        tokio::time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            // Inspect and Stop an Active Plugin Run
            let root = super::support::tempdir()?;
            let host = Host::open(root.path(), super::support::settings(), super::support::service_settings()).await?;
            let entry = host.add_managed("execution", &super::support::execution_fixture()?, &[]).await?;
            let origin = host.materialize(&entry, "execution.execution.capture", super::support::parameters(29.0, 0, true)).await?;
            let cycle = host.start_cycle(vec![origin]).await?;
            let execution = cycle.executions[0].clone();
            host.next_prompt(&execution).await?;
            let active = host.capabilities(&execution)?;
            assert!(active.running && active.inspect);
            assert!(!active.start && !active.export);
            assert!(host.start_execution(&execution).await.is_err());
            host.stop_execution(&execution)?;
            cycle.wait().await?;
            let sealed = host.capabilities(&execution)?;
            assert!(sealed.inspect && sealed.export);
            assert!(!sealed.start && !sealed.running);
            assert!(host.start_execution(&execution).await.is_err());
            assert!(host.stop_execution(&execution).unwrap_err().to_string().to_lowercase().contains("stop"));
            let bytes = host.export_execution(&execution).await?;
            let mut archive = zip::ZipArchive::new(Cursor::new(&bytes))?;
            let exported: serde_json::Value = serde_json::from_reader(archive.by_name("data/execution.json")?)?;
            assert_eq!(exported[0]["identifier"], execution);

            // Another Tester's Host Imports the Sealed Execution, Once, and Can Export It Again
            let other = super::support::tempdir()?;
            let tester = Host::open(other.path(), super::support::settings(), super::support::service_settings()).await?;
            assert_eq!(tester.import_execution(&bytes).await?, execution);
            assert_eq!(tester.import_execution(&bytes).await?, execution);
            let imported = tester.execution(&execution)?;
            assert_eq!(imported.state, dokime_storage::ExecutionState::Sealed);
            assert_eq!(imported.execution.outcome, host.execution(&execution)?.execution.outcome);
            let provenance = imported.execution.provenance.clone().expect("imported executions record where they ran");
            assert_eq!(provenance.seal, host.execution(&execution)?.seal);
            assert!(tester.capabilities(&execution)?.export);
            let mut again = zip::ZipArchive::new(Cursor::new(tester.export_execution(&execution).await?))?;
            let reexported: serde_json::Value = serde_json::from_reader(again.by_name("data/execution.json")?)?;
            assert_eq!(reexported[0]["identifier"], execution);
            tester.shutdown().await?;

            // Running the Same Origin Again Creates New Evidence and Preserves the Earlier Execution
            let before = host.execution(&execution)?;
            let origin = before.execution.origin.clone().expect("plugin runs freeze their origin");
            let cycle = host.start_cycle(vec![origin]).await?;
            assert_ne!(cycle.executions[0], execution);
            let prompt = host.next_prompt(&cycle.executions[0]).await?;
            super::support::answer(&host, &cycle.executions[0], prompt)?;
            cycle.wait().await?;
            assert_eq!(host.execution(&execution)?, before);

            host.shutdown().await?;
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}
