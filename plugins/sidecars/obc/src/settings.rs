/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Bench Settings: Deployment Shape That Does Not Vary From Case to Case

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::path::PathBuf;
use std::time::Duration;

// Third Party Imports

// Local Imports
use dokime::templates::Context;
use dokime::{Result, Setting, SettingKind};

/* === Constants === */

pub const SAMPLE_INTERVAL: &str = "sample_interval";
pub const IMAGES_DIRECTORY: &str = "images_directory";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub fn catalog() -> [Setting; 2] {
    [
        Setting {
            identifier: SAMPLE_INTERVAL.into(),
            label: "Sample Interval".into(),
            description: "Host time between two observer samples; the simulated model advances one step per sample.".into(),
            kind: SettingKind::Duration {
                default: Duration::from_millis(1),
                minimum: Some(Duration::from_nanos(1)),
                maximum: None,
                choices: Vec::new(),
            },
            required: false,
        },
        Setting {
            identifier: IMAGES_DIRECTORY.into(),
            label: "Reference Images Directory".into(),
            description: "Directory containing the optional reference.png the start-up evidence step attaches.".into(),
            kind: SettingKind::Text { default: ".".into(), choices: Vec::new() },
            required: false,
        },
    ]
}

/// The Effective Observer Cadence for This Plugin Entry.
pub async fn sample_interval(ctx: &Context) -> Result<Duration> {
    ctx.setting(SAMPLE_INTERVAL).await
}

pub async fn images_directory(ctx: &Context) -> Result<PathBuf> {
    Ok(ctx.setting::<String>(IMAGES_DIRECTORY).await?.into())
}

/* === Private Functions === */

/* === Tests === */
