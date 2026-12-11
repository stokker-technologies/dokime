/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Saved Reports Retain Exact Bytes and Refuse Tampering After Restart

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports

use dokime_storage::{Result, Store};
use harmos_protocol::model::FileReference;

use dokime_protocol::host::ExecutionOutcome;
use dokime_protocol::model::Document;
use dokime_protocol::model::Import;
use dokime_protocol::model::Metadata;
use dokime_protocol::model::Origin;
use dokime_protocol::model::Termination;
use dokime_protocol::model::Value;
use dokime_protocol::model::origin;
use dokime_protocol::model::value;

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
async fn report_seal_retains_stored_document_bytes() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, attached) = Store::open_attached(root.path()).await?;
    store.create(&dokime_storage::Execution {
        identifier: "report".into(),
        cycle: "report".into(),
        origin: Some(Origin {
            kind: Some(origin::Kind::Import(Import::default())),
        }),
        ..Default::default()
    })?;
    store.close("report", Termination::Completed, ExecutionOutcome::default()).await?;
    store.seal("report", Default::default())?;
    let seal = store.cut("report")?.seal;
    let document = Document {
        metadata: Some(Metadata {
            attributes: (0..7).map(|index| (format!("field-{index}"), Value { kind: Some(value::Kind::Integer(index)) })).collect(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let file = FileReference {
        length: 13,
        sha256: vec![7; 32],
        ..Default::default()
    };
    let report = store.seal_report("report", &seal, document, file)?;
    assert!(store.seal_report("report", &[0; 32], Document::default(), FileReference::default()).is_err());
    drop(store);
    attached.close().await?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    store.verify_report("report", &report)?;
    // A Different File or Document Breaks the Report's Seal.
    let mut altered = report.clone();
    altered.file.as_mut().unwrap().sha256[0] ^= 1;
    assert!(store.verify_report("report", &altered).is_err());
    let mut altered = report;
    altered.document.as_mut().unwrap().metadata.as_mut().unwrap().attributes.remove("field-0");
    assert!(store.verify_report("report", &altered).is_err());
    Ok(())
}
