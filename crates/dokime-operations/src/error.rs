/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution Host

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use harmos_runtime::failure::Report;

// Third Party Imports

// Local Imports

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Unimplemented(String),

    #[error("{0}")]
    Unavailable(String),

    #[error("{0}")]
    Cancelled(String),

    #[error("{0}")]
    NotFound(String),

    #[error("{0}")]
    Stale(String),

    #[error("{0}")]
    Conflict(String),

    #[error("{0}")]
    Precondition(String),

    #[error("{0}: Operation Deadline Expired")]
    Deadline(String),

    #[error(transparent)]
    Storage(#[from] dokime_storage::Error),

    #[error("Rebuild the Plugin Against the Host Protocol: {0}")]
    Decode(#[from] prost::DecodeError),

    #[error("{0}")]
    Invalid(String),

    #[error("{0}")]
    Permission(String),

    #[error(transparent)]
    Caller(#[from] harmos_runtime::Failure),

    #[error("{0}")]
    Bound(String),

    #[error("{action}: {}", Report(.source))]
    Native {
        action: &'static str,

        #[source]
        source: harmos_runtime::Error,
    },
}

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
