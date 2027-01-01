/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Intentional Interval Gaps Remain Execution Evidence

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    collections::HashMap,
    error::Error,
    num::{NonZeroU32, NonZeroUsize},
    time::Duration,
};

// Third Party Imports
use serde_json::Value;
use tonic::transport::Endpoint;

// Local Imports
use super::{client_runs_thermal_suite_over_grpc::HostProcess, support};
use dokime_client_internal::Client;
use dokime_protocol::host::evidence::{
    AnnotationOwner, AnnotationOwnerOwner, AnnotationSelection, ExecutionNoteOwner, annotation_owner_owner,
};
use dokime_protocol::model::Termination;
use dokime_runtime::Host;
use dokime_storage::Store;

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
fn window_lag_recovers() -> Result<(), Box<dyn Error>> {
    support::run(Box::pin(async {
        // Let the Fixture Advance Virtual Time Beyond a Window, Then Resume on the Next Timely Wake.
        let root = support::tempdir()?;
        let mut settings = support::settings();
        settings.placement.interval_window = Duration::from_millis(10);
        settings.placement.interval_lag = NonZeroU32::new(2).unwrap();
        let host = Host::open(root.path(), settings, support::service_settings()).await?;
        let entry = host.add_managed("boundary", &support::boundary_fixture()?, &[]).await?;
        let origin = host.materialize(&entry, "execution.execution.lag", HashMap::new()).await?;
        let cycle = host.start_cycle(vec![origin], "").await?.wait().await?;
        let execution = &cycle.executions[0];

        // Intentional Holes Retain Their Extent Without Interrupting the Execution or Losing Later Samples.
        assert_eq!(Termination::try_from(execution.execution.termination)?, Termination::Completed);
        assert!(!execution.evidence.iter().any(|evidence| evidence.kind == "streams:failure"));
        let gaps = execution.evidence.iter().filter(|evidence| evidence.kind == "streams:gap").collect::<Vec<_>>();
        let lagged = execution
            .samples
            .iter()
            .filter(|sample| sample.stream == "execution.window.lag")
            .map(|sample| sample.source_ns)
            .collect::<Vec<_>>();
        let kinds = execution.evidence.iter().map(|evidence| evidence.kind.as_str()).collect::<Vec<_>>();
        assert!(
            !gaps.is_empty(),
            "No Stream Gap Among {kinds:?}; {} Lag Samples Span {:?}..{:?}",
            lagged.len(),
            lagged.first(),
            lagged.last()
        );
        let ended_ns = execution.evidence.iter().filter(|evidence| evidence.kind == "step:end").map(|evidence| evidence.source_ns).max();
        let ended_ns = ended_ns.unwrap();
        let last_ns = lagged.iter().copied().max().unwrap();
        let (mut accounted_ns, mut resumed, mut total) = (last_ns, false, 0);
        for evidence in gaps {
            let gap: Value = serde_json::from_slice(&evidence.payload)?;
            assert_eq!(gap["stream"], "execution.window.lag");
            let missed = gap["missed"].as_u64().unwrap();
            let start_ns = gap["start_ns"].as_i64().unwrap();
            let end_ns = gap["end_ns"].as_i64().unwrap();
            assert!(missed > 0);
            total += missed;
            assert_eq!(end_ns - start_ns, i64::try_from(missed)? * 1_000_000);
            assert_eq!(evidence.source_ns, start_ns);
            assert!(last_ns >= end_ns || end_ns > ended_ns, "Only the Gap the Stream Ends On Has No Later Sample");
            resumed |= last_ns >= end_ns;
            accounted_ns = accounted_ns.max(end_ns - 1_000_000);
            assert!(
                !execution.samples.iter().any(|sample| sample.stream == gap["stream"] && (start_ns..end_ns).contains(&sample.source_ns))
            );
        }

        // Every Sample Due by the Last Step's End Is Stored or Inside a Gap, Even When the Stream Ends on One.
        assert!(resumed, "Sampling Resumes After a Gap");
        assert!(accounted_ns >= ended_ns, "Samples Are Accounted Through {accounted_ns} ns, but the Step Ended at {ended_ns} ns");
        host.shutdown().await?;
        drop(host);

        // Reopening the Root Preserves the Same Gap Evidence After Execution Settlement.
        let store = Store::open(root.path())?;
        let through = store.cut(&execution.execution.identifier)?.frontier;
        let saved = store.evidence_page(&execution.execution.identifier, 0, through, NonZeroUsize::new(1000).unwrap())?;
        assert_eq!(saved, execution.evidence);
        drop(store);

        // The Operator Reads One Note That Counts Every Missed Sample.
        let process = HostProcess::start(root.path()).await?;
        let client = Client::from_channel(Endpoint::from_shared(process.url.clone())?.connect().await?, support::client_settings())?;
        let owner = annotation_owner_owner::Kind::Execution(ExecutionNoteOwner {
            cycle_id: execution.execution.cycle.clone(),
            execution_id: execution.execution.identifier.clone(),
        });
        let selection = AnnotationSelection {
            owner: Some(AnnotationOwner {
                owner: Some(AnnotationOwnerOwner { kind: Some(owner) }),
            }),
            ..Default::default()
        };
        let notes = client.evidence.notes.list(selection).await?.notes;
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].message.ends_with(&format!("Missed Samples by Stream: execution.window.lag ({total})")), "{}", notes[0].message);
        process.close().await?;
        Ok(())
    }))
}
