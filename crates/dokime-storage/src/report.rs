/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Published Execution Reports

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use harmos_protocol::model::FileReference;
use prost::{Message, encoding};
use sha2::{Digest, Sha256};

// Local Imports
use crate::{Error, Result, Store};

use dokime_protocol::model::Document;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Clone, PartialEq, Message)]
pub struct Report {
    #[prost(string, tag = "1")]
    pub execution: String,

    #[prost(string, tag = "2")]
    pub identifier: String,

    #[prost(bytes = "vec", tag = "3")]
    pub execution_seal: Vec<u8>,

    #[prost(message, optional, tag = "4")]
    pub document: Option<Document>,

    /// The Rendered HTML Lives Only in This Native File; Its Digest Is Part of the Seal.
    #[prost(message, optional, tag = "7")]
    pub file: Option<FileReference>,

    #[prost(bytes = "vec", tag = "6")]
    pub seal: Vec<u8>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    /// Seal a Report of This Sealed Execution's Fixed Snapshot; the Caller Retains It With Its File.
    pub fn seal_report(&self, execution: &str, execution_seal: &[u8], document: Document, file: FileReference) -> Result<Report> {
        self.require_snapshot(execution, execution_seal, "Publish Report: Render a Fixed Snapshot of This Sealed Execution")?;
        let mut report = Report {
            execution: execution.into(),
            execution_seal: execution_seal.into(),
            document: Some(document),
            file: Some(file),
            ..Default::default()
        };
        // Seal the Exact Serialized Document, Including Map Entry Order, Once.
        report.seal = report_digest(&report.encode_to_vec())?;
        report.identifier = report.seal.iter().map(|byte| format!("{byte:02x}")).collect();
        Ok(report)
    }
    /// Check a Retained Report Against Its Own Seal and Its Execution's Current Seal.
    pub fn verify_report(&self, execution: &str, report: &Report) -> Result<()> {
        let identifier: String = report.seal.iter().map(|byte| format!("{byte:02x}")).collect();
        if report.execution != execution || report.seal != report_digest(&report.encode_to_vec())? || report.identifier != identifier {
            return Err(Error::Invalid("Read Report: Restore a Valid Backup of the Published Report".into()));
        }
        self.require_snapshot(execution, &report.execution_seal, "Read Report: Restore the Execution Matching the Published Snapshot")
    }
    fn require_snapshot(&self, execution: &str, expected: &[u8], refusal: &str) -> Result<()> {
        let (state, payload, seal): (i32, Vec<u8>, Vec<u8>) =
            self.reader()?.query_row("SELECT state,payload,seal FROM executions WHERE id=?1", [execution], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;
        if state != 2 || seal != expected || !self.verify_seal(execution, &payload, &seal)? {
            return Err(Error::Invalid(refusal.into()));
        }
        Ok(())
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn report_digest(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut hash = Sha256::new();
    let mut remaining = bytes;
    while !remaining.is_empty() {
        let start = bytes.len() - remaining.len();
        let (tag, wire) = encoding::decode_key(&mut remaining)?;
        encoding::skip_field(wire, tag, &mut remaining, encoding::DecodeContext::default())?;
        if tag != 2 && tag != 6 {
            hash.update(&bytes[start..bytes.len() - remaining.len()]);
        }
    }
    Ok(hash.finalize().to_vec())
}

/* === Tests === */
