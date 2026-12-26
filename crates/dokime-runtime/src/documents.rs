/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Frozen Execution Reports

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::{Host, Result};
use dokime_protocol::host::ReportsCreateResponse;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Host {
    /// A Sealed Execution's Frozen Report, Once Its Seal or First Reader Froze It.
    pub async fn report(&self, execution: &str) -> Result<Option<ReportsCreateResponse>> {
        let context = self.executions.context("Read Report")?;
        Ok(dokime_operations::host::reports::create::frozen(&context, execution).await?)
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
