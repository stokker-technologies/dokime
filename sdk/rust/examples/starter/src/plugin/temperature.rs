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
use dokime::plugin::{Observer, Schedule};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(dokime::Stream)]
#[dokime(package = "starter_project")]
pub struct Temperature {
    #[dokime(label = "Temperature", unit = "°C")]
    pub celsius: f64,
}

#[derive(Default)]
pub struct TemperatureObserver;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Schedule for TemperatureObserver {
    const INTERVAL: Duration = Duration::from_millis(100);
}

impl Observer for TemperatureObserver {
    type Streams = Temperature;

    async fn sample(&mut self, _ctx: &Context) -> Result<Temperature> {
        Ok(Temperature { celsius: 21.5 })
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
