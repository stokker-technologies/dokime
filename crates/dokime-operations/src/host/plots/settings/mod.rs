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

pub(crate) fn key(scope: &dokime_protocol::host::DocumentScope, plot: &str) -> String {
    if scope.execution_id.is_empty() {
        format!("plot-settings:cycle/{}/{}/{plot}", scope.cycle_id, scope.case_id)
    } else {
        format!("plot-settings:{}/{plot}", scope.execution_id)
    }
}
