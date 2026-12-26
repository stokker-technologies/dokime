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

pub mod get;
pub mod set;

/* === Constants === */

/// The `settings.toml` Table Holding the Storage Sources.
pub(crate) const KEY: &str = "storage-sources";
