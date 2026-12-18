/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Client Report Download Story

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::error::Error;

// Third Party Imports
use sha2::{Digest, Sha256};
use tonic::transport::Endpoint;

// Local Imports
use super::client_runs_thermal_suite_over_grpc::HostProcess;
use dokime_client_internal::Client;
use dokime_client_internal::ExecutionsGetOptions;
use dokime_client_internal::ReportOrigin;
use dokime_client_internal::ReportState;
use dokime_client_internal::ReportSubject;
use dokime_client_internal::ReportsCreateOptions;
use dokime_protocol::host::report_subject;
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
fn client_downloads_execution_report() -> Result<(), Box<dyn Error>> {
    super::support::run(Box::pin(async {
        tokio::time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            // Seal an Execution; Sealing Freezes Its Report Once
            let root = super::support::tempdir()?;
            let credential_root = super::support::tempdir()?;
            let credentials = super::support::CredentialStore::start(credential_root.path()).await?;
            let host = Host::open(root.path(), super::support::settings(), super::support::service_settings()).await?;
            let entry = host.add_managed("execution", &super::support::execution_fixture()?, &[]).await?;
            let origin = host.materialize(&entry, "execution.execution.capture", super::support::parameters(23.0, 0, true)).await?;
            let cycle = host.start_cycle(vec![origin]).await?;
            let identifier = cycle.executions[0].clone();
            let prompt = host.next_prompt(&identifier).await?;
            super::support::answer(&host, &identifier, prompt)?;
            cycle.wait().await?;
            let before = host.execution(&identifier)?;
            let frozen = host.report(&identifier).await?.and_then(|report| report.file).expect("sealing froze the report");
            host.shutdown().await?;
            drop(host);

            // Create Returns the Frozen Report After Restart, for Every Request
            let process = HostProcess::start_with_environment(root.path(), &credentials.environment).await?;
            let channel = Endpoint::from_shared(process.url.clone())?.connect().await?;
            let client = Client::from_channel(channel, super::support::client_settings())?;
            let subject = ReportSubject {
                kind: Some(report_subject::Kind::Execution(identifier.clone())),
            };
            let download = |request_id: &str| {
                client.reports.create_with(
                    subject.clone(),
                    ReportsCreateOptions {
                        request_id: Some(request_id.into()),
                        ..Default::default()
                    },
                )
            };
            let created = download("first").await?;
            assert_eq!(created.file.as_ref(), Some(&frozen));
            assert_eq!(created.report.as_ref().unwrap().origin, ReportOrigin::Sealed as i32);
            assert_eq!(download("second").await?.file, created.file);
            let current = client.executions.get_with(identifier.clone(), ExecutionsGetOptions { at: None, ..Default::default() }).await?;
            assert_eq!(current.execution.unwrap().report.unwrap().state, ReportState::Ready as i32);

            // The File Holds the Execution's Native Capture
            let mut html = Vec::new();
            while (html.len() as u64) < frozen.length {
                let part = client.files.read(frozen.clone(), html.len() as u64, 1 << 20).await?;
                assert!(!part.data.is_empty());
                html.extend(part.data);
            }
            assert_eq!(Sha256::digest(&html).as_slice(), frozen.sha256);
            let capture = super::documents_and_reports::decode_report(&html)?;
            assert_eq!(
                capture.executions[0].detail.as_ref().unwrap().execution.as_ref().unwrap().summary.as_ref().unwrap().execution_id,
                identifier
            );
            assert!(!capture.executions[0].plots.as_ref().unwrap().envelopes.is_empty());
            // The Report Carries the Answered Prompt Itself, Not Only the Records Naming It.
            let prompts = capture.executions[0].prompts.iter().flat_map(|page| &page.prompts).collect::<Vec<_>>();
            assert!(prompts.iter().any(|prompt| prompt.response.is_some()));
            process.close().await?;

            // Downloads Leave the Sealed Evidence Unchanged
            let (store, attached) = Store::open_attached(root.path()).await?;
            assert_eq!(store.read(&identifier)?, before);
            drop(store);
            attached.close().await?;
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}
