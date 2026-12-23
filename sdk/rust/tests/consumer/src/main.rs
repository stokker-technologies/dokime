/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Public SDK Consumer

/* === Modules === */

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
#[dokime(label = "Temperature")]
struct Temperature {
    #[dokime(label = "Temperature", unit = "°C")]
    celsius: f64,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

fn main() -> dokime::Result<()> {
    use dokime::prelude::*;
    let temperature = Producer::new(Temperature::stream(), async |_, publisher| publisher.publish(Temperature { celsius: 21.5 }).await);
    Plugin {
        identifier: "consumer".into(),
        label: "Consumer".into(),
        streams: vec![temperature],
        ..Plugin::of::<()>("1.0.0")
    }
    .declarations()?;
    Ok(())
}

/* === Tests === */
