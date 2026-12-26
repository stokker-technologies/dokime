// SPDX-License-Identifier: Apache-2.0

// A Client Follows a Long Stream and Receives Each Sample Once.

/* === Imports === */

use std::{error::Error, num::NonZeroUsize, ops::Range, sync::Arc, time::Duration};

use harmos_protocol::model::{Declarations, PageRequest, StreamDeclaration};
use harmos_protocol::policy::UNBOUNDED;
use prost::Message;
use tokio_stream::StreamExt;

use crate::{CaptureSettings, ControlledClock, Host, HostSettings, PlacementSettings};
use dokime_operations::host::ClientSettings;
use dokime_operations::host::backend::overview;
use dokime_operations::host::evidence::samples::{list, watch};
use dokime_protocol::host::ExecutionOutcome;
use dokime_protocol::host::backend::{OverviewGetRequest, OverviewWatchRequest, OverviewWatchResponse};
use dokime_protocol::host::evidence::{SamplesListRequest, SamplesWatchRequest, TelemetrySample};
use dokime_protocol::model::{EvidenceScope, Import, Origin, Termination, origin};
use dokime_storage::{Evidence, Execution, Sample, StorageSettings, storage_defaults};
use dokime_test_support::credentials;

/* === Structs === */

#[derive(dokime::Message)]
#[dokime(package = "fixture.follow")]
struct Level {
    value: u64,
    limit: u64,
}

/* === Private Functions === */

/// The Samples of a Page, Each Checked to Hold Only the Selected `value` Field.
fn selected(samples: Vec<TelemetrySample>) -> Vec<TelemetrySample> {
    for sample in &samples {
        assert_eq!(sample.values.as_ref().unwrap().values.keys().collect::<Vec<_>>(), ["value"]);
        assert_eq!(Level::decode(sample.payload.as_slice()).unwrap().limit, 0, "Read Only the Selected Field");
    }
    samples
}

/* === Tests === */

#[test]
fn client_follows_a_long_stream_without_receiving_it_again() -> Result<(), Box<dyn Error>> {
    credentials::run(Box::pin(async {
        // Start the Host With Fifty-Sample Pages.
        let root = credentials::tempdir()?;
        let settings = HostSettings {
            installation: None,
            placement: PlacementSettings {
                reconnect_delay: Duration::from_secs(1),
                stream_window: NonZeroUsize::new(8).unwrap(),
                interval_window: crate::INTERVAL_WINDOW,
                interval_lag: crate::INTERVAL_LAG,
                message_bytes: NonZeroUsize::new(4 * 1024 * 1024).unwrap(),
                plugin_load: crate::PLUGIN_LOAD,
            },
            // The Story Flushes Explicitly, So Admitted Samples Stay Pending Until It Asks.
            storage: StorageSettings {
                flush_interval: Duration::from_secs(86_400),
                ..storage_defaults()
            },
            clock: Arc::new(ControlledClock::manual(1_000_000_000)),
            capture: CaptureSettings::default(),
            credentials: credentials::namespace(),
        };
        let operations = ClientSettings {
            read_timeout: crate::PLUGINS_TIMEOUT,
            mutation_timeout: crate::PLUGINS_TIMEOUT,
            watch_timeout: UNBOUNDED,
            max_cases: 1000,
            page_items: 50,
            message_bytes: settings.placement.message_bytes.get(),
            stream_buffer: settings.placement.stream_window.get(),
        };
        let host = Host::open(root.path(), settings, operations).await?;
        let context = &host.assembly.as_ref().unwrap().context;

        // Capture a History Longer Than One Page.
        let catalog = Declarations {
            types: Some(<Level as dokime::encoding::contract::Message>::types()),
            streams: vec![StreamDeclaration {
                id: "levels".into(),
                row: <Level as dokime::encoding::contract::Message>::name(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let execution = Execution {
            identifier: "execution".into(),
            cycle: "cycle".into(),
            origin: Some(Origin {
                kind: Some(origin::Kind::Import(Import::default())),
            }),
            catalog: catalog.encode_to_vec(),
            ..Default::default()
        };
        host.store.create(&execution)?;
        host.store.open_stream("execution", "levels")?;
        let capture = async |sequences: Range<u64>| -> Result<u64, Box<dyn Error>> {
            let samples = sequences
                .map(|sequence| Sample {
                    stream: "levels".into(),
                    sequence,
                    source_ns: sequence as i64 * 1_000_000,
                    row: Level { value: sequence, limit: 100 }.encode_to_vec(),
                    ..Default::default()
                })
                .collect::<Vec<_>>();
            host.store.append_samples("execution", &samples).await?;
            Ok(host.store.flush().await?)
        };
        capture(0..120).await?;

        // List Only the Selected Field; an Undeclared Field Is Refused.
        let scope = Some(EvidenceScope {
            execution_id: Some("execution".into()),
            ..Default::default()
        });
        let request = SamplesListRequest {
            scope: scope.clone(),
            fields: vec!["value".into()],
            ..Default::default()
        };
        let listed = selected(list::handle(context, request.clone()).await?.samples);
        assert_eq!(listed.iter().map(|sample| sample.sequence).collect::<Vec<_>>(), (0..50).collect::<Vec<_>>());

        // A Reply Byte Bound Splits the History Into Pages at One Cut; a Bound Below One Sample Is Refused.
        let mut bounded = SamplesListRequest {
            page: Some(PageRequest { max_bytes: 1024, ..Default::default() }),
            ..request.clone()
        };
        let mut paged = Vec::new();
        loop {
            let reply = list::handle(context, bounded.clone()).await?;
            assert!(reply.encoded_len() <= 1024 && !reply.samples.is_empty());
            let token = reply.next_page_token.clone();
            bounded.at = reply.resolved_at.clone();
            bounded.page.as_mut().unwrap().page_token = token.clone();
            paged.extend(selected(reply.samples).iter().map(|sample| sample.sequence));
            if token.is_empty() {
                break;
            }
            let uncut = SamplesListRequest { at: None, ..bounded.clone() };
            assert!(list::handle(context, uncut).await.is_err(), "Continue Only at the Returned Cut");
        }
        assert_eq!(paged, (0..120).collect::<Vec<_>>());
        bounded.page = Some(PageRequest { max_bytes: 256, ..Default::default() });
        assert!(matches!(list::handle(context, bounded).await, Err(dokime_operations::Error::Bound(_))));
        let undeclared = SamplesListRequest {
            fields: vec!["missing".into()],
            ..request
        };
        assert!(list::handle(context, undeclared).await.is_err());

        // Follow Every Sample, and Separately Only the Newest Two.
        let request = SamplesWatchRequest {
            scope,
            fields: vec!["value".into()],
            ..Default::default()
        };
        let mut every = watch::handle(context, request.clone()).await?;
        let latest = SamplesWatchRequest {
            latest: true,
            page: Some(PageRequest { page_size: 2, ..Default::default() }),
            ..request
        };
        let mut newest = watch::handle(context, latest).await?;

        // The Opening Pages Carry the History Once, the Latest Opening Only Its Newest Page.
        let mut opening = Vec::new();
        while opening.len() < 120 {
            let frame = every.next().await.unwrap()?;
            assert!(frame.opening);
            opening.extend(selected(frame.samples).iter().map(|sample| sample.sequence));
        }
        assert_eq!(opening, (0..120).collect::<Vec<_>>());
        let frame = newest.next().await.unwrap()?;
        assert!(frame.opening);
        assert_eq!(selected(frame.samples).iter().map(|sample| sample.sequence).collect::<Vec<_>>(), [118, 119]);

        // Later Frames Carry Only the Samples Captured After the Opening, in Order, Even Across Pages.
        capture(120..180).await?;
        let mut followed = Vec::new();
        while followed.len() < 60 {
            let frame = every.next().await.unwrap()?;
            assert!(!frame.opening && frame.resync_required.is_none());
            followed.extend(selected(frame.samples).iter().map(|sample| sample.sequence));
        }
        assert_eq!(followed, (120..180).collect::<Vec<_>>());
        let mut tail = Vec::new();
        while tail.last() != Some(&179) {
            let frame = newest.next().await.unwrap()?;
            assert!(!frame.opening && frame.resync_required.is_none());
            tail.extend(selected(frame.samples).iter().map(|sample| sample.sequence));
        }
        assert!(tail.is_sorted() && tail.iter().all(|sequence| (120..180).contains(sequence)), "{tail:?}");

        // Saved Samples and the Prompt Reach the Overview, and No Read Writes a View.
        let views = || -> rusqlite::Result<i64> {
            let database = rusqlite::Connection::open(root.path().join("evidence/storage.sqlite3"))?;
            database.query_row("SELECT COUNT(*) FROM storage_rows WHERE item LIKE 'view:%'", [], |row| row.get(0))
        };
        let counts = |frame: OverviewWatchResponse| frame.overview.unwrap().evidence_counts.unwrap();
        let mut overview = overview::watch::handle(context, OverviewWatchRequest::default()).await?;
        let opened = counts(overview.next().await.unwrap()?);
        host.store.create(&Execution {
            identifier: "quiet".into(),
            ..execution.clone()
        })?;
        host.store.open_stream("quiet", "levels")?;
        for sequence in 0..1000 {
            host.store
                .append_samples(
                    "quiet",
                    &[Sample {
                        stream: "levels".into(),
                        sequence,
                        row: Level { value: sequence, limit: 0 }.encode_to_vec(),
                        ..Default::default()
                    }],
                )
                .await?;
        }
        host.store
            .append(
                "quiet",
                Evidence {
                    kind: "prompt".into(),
                    ..Default::default()
                },
            )
            .await?;
        // Samples Reach Storage on the Flush Interval, So the Prompt Can Show Before the Last of Them.
        let mut next = counts(overview.next().await.unwrap()?);
        while next.prompts == opened.prompts || next.telemetry < opened.telemetry + 1000 {
            next = counts(overview.next().await.unwrap()?);
        }
        assert_eq!((next.prompts, next.telemetry), (opened.prompts + 1, opened.telemetry + 1000));
        overview::get::handle(context, OverviewGetRequest::default()).await?;
        assert_eq!(views()?, 0, "Reads Hold Their Views in Memory, Never in Storage");
        drop(overview);

        // Closing the Execution Ends Both Watches Without Sending Any Sample Again.
        host.store.close_streams("execution")?;
        host.store.close("execution", Termination::Completed, ExecutionOutcome::default()).await?;
        for frames in [&mut every, &mut newest] {
            while let Some(frame) = frames.next().await {
                assert!(frame?.samples.is_empty());
            }
        }
        drop((every, newest));
        host.shutdown().await?;
        Ok(())
    }))
}
