/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Modules === */

pub mod bundle;
pub mod installation;

#[cfg(feature = "installer")]
pub mod installer;

pub mod organization;
pub mod project;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{error, result};

// Third Party Imports

// Local Imports

/* === Constants === */

pub const DEFAULT_APPLICATION_ID: &str = "com.stokker.dokime";
pub const UPDATER_PUBLIC_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEM1M0IzREQzMjg1MjExOUQKUldTZEVWSW8wejA3eFpFQVpuSXJnWFRHK1VEWjdmdTZTUVQ0ODBjejBnWHdwQk9lNVNxbHBRYnYK";

/* === Macros === */

/* === Type Aliases === */

pub type Result<T> = result::Result<T, Box<dyn error::Error + Send + Sync>>;

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
