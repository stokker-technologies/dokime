/* ***
 *
 * Starter Project
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Temperature Observer

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::time::Duration;

// Third Party Imports

// Local Imports
use dokime::Result;
use dokime::operations::Context;
use dokime::plugin::Observer;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Default)]
pub struct Temperature;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Observer for Temperature {
    type Row = f64;
    const LABEL: Option<&'static str> = Some("Temperature [°C]");
    const INTERVAL: Duration = Duration::from_millis(100);

    async fn sample(&mut self, _ctx: &Context) -> Result<f64> {
        Ok(21.5)
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
