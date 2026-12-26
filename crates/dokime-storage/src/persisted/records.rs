/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Native Product History Declarations

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use harmos_domain::Identified;

// Local Imports

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// One Execution Fact (a Log Line, Step, Prompt, Answer, Outcome or Plugin Record), Scoped to Its Execution.
///
/// The row's item is the kind with `:` spelled `/`, so a kind's facts are one index range; its position is the
/// fact's position and its source time the fact's source time. A request's digest, when the fact answers one, is
/// the row's source.
#[derive(harmos_domain::Message, Clone, Debug, PartialEq)]
pub struct Evidence {
    pub step: String,
    pub operation: String,
    pub attempt: u32,
    pub receipt_ns: i64,
    pub payload: Vec<u8>,
    /// The Resource a Set Replaced, Empty for Other Facts.
    pub resource: String,
    /// The Content Fingerprint of the Request That Admitted It, Empty Without One.
    pub fingerprint: Vec<u8>,
    /// The Exact Source Time; the Row's Source Time Keeps It Only to the Platform Clock's Resolution (100 ns on Windows).
    pub source_ns: i64,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Identified for Evidence {
    const ID: &'static str = "dokime.evidence";
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
