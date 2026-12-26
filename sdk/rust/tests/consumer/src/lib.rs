/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Shared Resource Fixture Data

/* === Modules === */

pub mod capture;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(dokime::Stream)]
#[dokime(package = "resources.v1", identifier = "state", label = "Resource State")]
pub struct ResourceState {
    #[dokime(label = "Device Present Before")]
    pub before: bool,
    #[dokime(label = "Device Present")]
    pub present: bool,
    #[dokime(label = "Devices Dropped")]
    pub dropped: u64,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
