/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Published Execution Reports, Retained Natively Beside Their HTML Files

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Third Party Imports
use harmos_operations::storage::{GetFileBytes, GetFileBytesRequest};
use harmos_protocol::model::FileReference;
use harmos_runtime::storage;
use prost::Message;

// Local Imports
use crate::host::files::transfer;
use crate::host::storage::administration;
use crate::{Error, Result, host::Context};
use dokime_protocol::model::Document;
use dokime_storage::Report;
use dokime_storage::persisted::Scope;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Seal and Retain a Report of a Sealed Execution's Fixed Snapshot With Its Native HTML File.
pub(crate) async fn publish(
    context: &Context, execution: &str, execution_seal: &[u8], document: Document, file: FileReference,
) -> Result<Report> {
    let report = context.host.store().seal_report(execution, execution_seal, document, file)?;
    let key = format!("{}{}", prefix(execution), report.identifier);
    administration::retain(context, &key, Scope::Execution(execution).identifier()?, &report).await
}

/// An Execution's Published Reports in Identifier Order, Without Verifying Their Seals.
pub(crate) async fn stored(context: &Context, execution: &str) -> Result<Vec<Report>> {
    let (entries, _) = administration::scan(context, &prefix(execution), None).await?;
    entries.iter().map(|entry| Ok(Report::decode(entry.payload.as_slice())?)).collect()
}

/// An Execution's Published Reports, Each Checked Against Its Seal and Its Execution's Snapshot.
pub async fn verified(context: &Context, execution: &str) -> Result<Vec<Report>> {
    let reports = stored(context, execution).await?;
    for report in &reports {
        context.host.store().verify_report(execution, report)?;
    }
    Ok(reports)
}

/// Read a Report's Complete Native HTML.
pub(crate) async fn html(context: &Context, file: &FileReference) -> Result<Vec<u8>> {
    let length = file.length;
    let file = storage::FileReference::try_from(file.clone()).map_err(|cause| Error::Invalid(format!("Read Report: {cause}")))?;
    let max_bytes = transfer::chunk_bytes(context).await? as u64;
    let mut html = Vec::new();
    while (html.len() as u64) < length {
        let request = GetFileBytesRequest {
            file: Some(file.clone()),
            offset: html.len() as u64,
            max_bytes,
            at: None,
        };
        let response = context.storage::<GetFileBytes>(request).await?;
        if response.data.is_empty() {
            return Err(Error::Precondition("Read Report: Restore Its Complete File".into()));
        }
        html.extend(response.data);
    }
    Ok(html)
}

/* === Private Functions === */

fn prefix(execution: &str) -> String {
    format!("published-report/{execution}/")
}

/* === Tests === */
