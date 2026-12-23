/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Plugins Reach Only Their Own Execution's Files

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    error::Error,
    sync::{Arc, atomic::AtomicU32},
};

// Third Party Imports
use harmos_protocol::host::PluginEntry;
use harmos_protocol::model::FileMetadata;
use prost_types::Timestamp;
use sha2::{Digest, Sha256};

// Local Imports
use super::growing_artifacts::{operations, settings};
use crate::Host;
use dokime_operations::host::Context;
use dokime_operations::host::files::uploads::{append, create, get, publish};
use dokime_operations::host::files::{read, watch};
use dokime_operations::{Clock, Error as HostError, Resources};
use dokime_protocol::host::files::{UploadsAppendRequest, UploadsCreateRequest, UploadsGetRequest, UploadsPublishRequest};
use dokime_protocol::host::{FilesReadRequest, FilesWatchRequest, files_watch_request::Target};
use dokime_protocol::model::{Origin, PluginRun, origin};
use dokime_storage::Execution;
use dokime_test_support::credentials;

/* === Structs === */

struct FixedClock;

/* === Implementations === */

impl Clock for FixedClock {
    fn now_ns(&self) -> i64 {
        1_000_000_000
    }
}

/* === Private Functions === */

/// The Context a Plugin Running in `execution` Calls the Host With.
fn plugin(host: &Host, execution: &str) -> Context {
    let context = host.assembly.as_ref().unwrap().context.clone();
    let caller = Resources {
        plugin: Arc::new(PluginEntry::default()),
        context: context.clone(),
        store: host.store.clone(),
        execution: execution.into(),
        capturing_executions: Vec::new(),
        step: String::new(),
        operation: String::new(),
        attempt: Arc::new(AtomicU32::new(1)),
        clock: Arc::new(FixedClock),
        prompts: host.prompts.clone(),
        written: Default::default(),
    };
    Context {
        caller: Some(caller),
        ..context.as_ref().clone()
    }
}

fn refused<T>(result: Result<T, HostError>) -> bool {
    matches!(result, Err(HostError::Permission(_)))
}

/* === Tests === */

#[test]
fn a_plugin_cannot_reach_another_executions_upload_or_file() -> Result<(), Box<dyn Error>> {
    credentials::run(Box::pin(async {
        // Open Two Running Plugin Executions
        let root = credentials::tempdir()?;
        let host = Host::open(root.path(), settings(), operations()).await?;
        for identifier in ["first", "second"] {
            host.store.create(&Execution {
                identifier: identifier.into(),
                cycle: "cycle".into(),
                origin: Some(Origin {
                    kind: Some(origin::Kind::PluginRun(PluginRun {
                        plugin: "plugin".into(),
                        template: "template".into(),
                        digest: vec![1],
                        started_at: Some(Timestamp::default()),
                        test_case: Some(Default::default()),
                    })),
                }),
                ..Default::default()
            })?;
        }
        let (first, second) = (plugin(&host, "first"), plugin(&host, "second"));

        // The First Execution's Plugin Opens an Upload and Writes Into It
        let data = b"calibration".to_vec();
        let metadata = FileMetadata {
            media_type: "text/plain".into(),
            ..Default::default()
        };
        let opened = UploadsCreateRequest {
            metadata: Some(metadata),
            request_id: "create".into(),
        };
        let created = create::handle(&first, opened).await?;
        let upload = created.upload.expect("a created upload");
        let appended = UploadsAppendRequest {
            upload: Some(upload.clone()),
            offset: 0,
            data: data.clone(),
            request_id: "append".into(),
        };
        let upload = append::handle(&first, appended).await?.upload.expect("an appended upload");

        // The Second Execution's Plugin Knows Its ID but Can Neither Read, Watch nor Write It
        let selected = UploadsGetRequest { upload: Some(upload.clone()), at: None };
        assert!(refused(get::handle(&second, selected.clone()).await));
        let watched = FilesWatchRequest {
            target: Some(Target::Upload(upload.clone())),
            offset: 0,
            at: None,
        };
        assert!(refused(watch::handle(&second, watched.clone()).await));
        let foreign = UploadsAppendRequest {
            upload: Some(upload.clone()),
            offset: data.len() as u64,
            data: b"!".to_vec(),
            request_id: "foreign".into(),
        };
        assert!(refused(append::handle(&second, foreign).await));

        // Its Own Plugin and Clients Still Reach It
        get::handle(&first, selected).await?;
        watch::handle(&first, watched.clone()).await?;
        watch::handle(&host.assembly.as_ref().unwrap().context, watched).await?;

        // Once Published, Claiming the Second Execution's Scope on Its Reference Does Not Open It Either
        let published = UploadsPublishRequest {
            upload: Some(upload),
            length: data.len() as u64,
            sha256: Sha256::digest(&data).to_vec(),
            request_id: "publish".into(),
        };
        let file = publish::handle(&first, published).await?.upload.expect("a published file");
        let mut forged = file.clone();
        forged.metadata.as_mut().expect("published metadata").scope = Some("execution/second".into());
        let read = |file| FilesReadRequest {
            file: Some(file),
            offset: 0,
            max_bytes: 0,
            at: None,
        };
        assert!(read::handle(&second, read(file.clone())).await.is_err());
        assert!(read::handle(&second, read(forged)).await.is_err());
        assert_eq!(read::handle(&first, read(file)).await?.data, data);

        host.shutdown().await?;
        Ok(())
    }))
}
