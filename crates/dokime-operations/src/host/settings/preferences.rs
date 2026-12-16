/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Client gRPC Services

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::{Error, Result, host::Context};

use dokime_protocol::host::ApplicationAppearance;
use dokime_protocol::host::ApplicationSettings;
use dokime_protocol::host::ClientPreferences;
use dokime_protocol::host::Density;
use dokime_protocol::host::ReportDefaults;
use dokime_protocol::host::SettingsGetResponse;
use dokime_protocol::host::SyncSettings;
use dokime_protocol::host::TelemetryPreferences;
use dokime_protocol::host::ThemeMode;
use dokime_protocol::host::WorkstationSettings;
use dokime_protocol::model::Downsample;
use harmos_protocol::model::ReadCut;
use std::time::Duration;

/* === Constants === */

/// The `settings.toml` Table Holding the Application Preferences.
pub(crate) const KEY: &str = "preferences";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

// Product Defaults Are Copied from the Old Application Preferences; Delete the Old Owner at Cutover.
pub(crate) fn initial() -> SettingsGetResponse {
    SettingsGetResponse {
        revision: Vec::new(),
        value: Some(ApplicationSettings {
            appearance: Some(ApplicationAppearance {
                theme_mode: ThemeMode::System as i32,
                density: Density::Comfortable as i32,
            }),
            report: Some(ReportDefaults {
                source_bytes: 64 * 1024 * 1024,
                value_depth: 128,
                table_rows: 32,
                plot_points: 15_360,
                plot_downsample: Downsample::Auto as i32,
            }),
            client: Some(ClientPreferences {
                connect_timeout_ms: 10_000,
                request_timeout_ms: 30_000,
            }),
            telemetry: Some(TelemetryPreferences { interval_ms: 1000 }),
            listener: None,
            sync: Some(SyncSettings {
                plugin: String::new(),
                interval_ms: 60_000,
            }),
            workstation: Some(WorkstationSettings::default()),
        }),
        resolved_at: None,
    }
}

/// Settings Live in `settings.toml` and Keep No History, So Every Read Returns the Current Value.
pub(crate) async fn read(context: &Context, _at: Option<ReadCut>) -> Result<SettingsGetResponse> {
    let initial = initial().value.unwrap();
    let (saved, revision) = crate::host::settings::saved::read::<ApplicationSettings>(context, KEY)?;
    let mut value = if revision.is_empty() { initial.clone() } else { saved };
    // Settings Saved Before Sync Existed Start With Its Defaults.
    value.sync = value.sync.or(initial.sync);
    value.workstation = value.workstation.or(initial.workstation);
    Ok(SettingsGetResponse {
        value: Some(value),
        revision,
        resolved_at: None,
    })
}

/// Who Runs Executions Here and on Which Machine, as Display Names: the Saved Names, Else the Signed-In User and the Computer Name.
pub async fn workstation(context: &Context) -> Result<(String, String)> {
    let saved = read(context, None).await?.value.and_then(|value| value.workstation).unwrap_or_default();
    let named = |name: String| Some(name.trim().to_owned()).filter(|name| !name.is_empty());
    let user = || ["USERNAME", "USER"].into_iter().find_map(|name| std::env::var(name).ok().and_then(named));
    let operator = named(saved.operator).or_else(user).unwrap_or_else(|| "Operator".into());
    let machine = named(saved.machine).unwrap_or_else(|| context.host.identity().display_name);
    Ok((operator, machine))
}

pub(crate) fn validate(settings: &ApplicationSettings) -> Result<()> {
    let appearance = settings.appearance.as_ref().ok_or_else(|| invalid("Supply Appearance Preferences"))?;
    if ThemeMode::try_from(appearance.theme_mode).is_err()
        || appearance.theme_mode == 0
        || Density::try_from(appearance.density).is_err()
        || appearance.density == 0
    {
        return Err(invalid("Choose a Valid Theme Mode and Density"));
    }
    let report = settings.report.as_ref().ok_or_else(|| invalid("Supply Report Defaults"))?;
    if report.source_bytes == 0
        || report.value_depth == 0
        || report.table_rows == 0
        || !(1..=100_000).contains(&report.plot_points)
        || report.plot_downsample == 0
        || Downsample::try_from(report.plot_downsample).is_err()
    {
        return Err(invalid("Supply Positive Report Bounds, at Most 100000 Plot Points and a Downsample Strategy"));
    }
    let client = settings.client.as_ref().ok_or_else(|| invalid("Supply Client Preferences"))?;
    duration(client.connect_timeout_ms)?;
    duration(client.request_timeout_ms)?;
    let telemetry = settings.telemetry.as_ref().ok_or_else(|| invalid("Supply Telemetry Preferences"))?;
    duration(telemetry.interval_ms)?;
    let sync = settings.sync.as_ref().ok_or_else(|| invalid("Supply Sync Settings"))?;
    duration(sync.interval_ms)?;
    if let Some(workstation) = &settings.workstation
        && (workstation.operator.chars().count() > 80 || workstation.machine.chars().count() > 80)
    {
        return Err(invalid("Keep the Operator and Machine Names Under 80 Characters"));
    }
    if settings.listener.is_some() {
        return Err(invalid("Configure the Listener Through Access.Listener.Set"));
    }
    Ok(())
}

fn invalid(message: &str) -> Error {
    Error::Invalid(format!("Save Settings: {message}"))
}

fn duration(value: u64) -> Result<()> {
    if value == 0 || value > (1_u64 << 53) - 1 || Duration::from_millis(value).as_nanos() > i64::MAX as u128 {
        return Err(invalid("Supply a Positive Exact Duration Within the Clock Range"));
    }
    Ok(())
}

/* === Tests === */
