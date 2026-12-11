/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Stream Samples: Codecs of Frozen Rows, Admission Through the Harmos Writer and Reads of Stored Chunks

/* === Modules === */

pub(crate) mod aggregates;
pub(crate) mod codec;
pub(crate) mod config;
pub(crate) mod layout;
pub(crate) mod previews;
mod reader;
pub(crate) mod samples;
pub(crate) mod summary;

/* === Re-Exports === */

pub use reader::BatchSelection;
pub(crate) use reader::SampleReads;

/* === Imports === */

// Standard Library Imports
use std::{collections::BTreeMap, sync::Arc};

// Local Imports
use codec::Codec;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/// Stream Codecs by Execution and Stream; Streams Sharing a Row Type Share One Codec.
pub(crate) type Codecs = BTreeMap<(String, String), Arc<Codec>>;

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
