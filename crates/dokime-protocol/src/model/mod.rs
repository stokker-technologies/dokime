/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Shared Model Contracts

/* === Modules === */

mod documents;
pub(crate) mod execution;
mod expressions;
pub mod labels;
pub(crate) mod metadata;
mod plots;

/* === Re-Exports === */

pub use crate::dokime::model::v1::*;
pub use documents::{MAX_LAYOUT_COLUMNS, duplicate_card, for_each_leaf_mut, retain_leaves};
pub use expressions::{ExpressionSource, RecordName};
pub use metadata::{plugin_label, plugin_metadata, written_streams};

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports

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
