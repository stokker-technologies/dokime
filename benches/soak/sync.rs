/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Sync the Soak Host Through the Fabric Plugin to a Shared Store, So Sync Runs Under Soak Load

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;
use std::path::Path;

// Third Party Imports
use tokio::net::TcpStream;

// Local Imports
use super::{Result, plugin_placement, ready};
use dokime::{Metadata, SecretWritable};
use dokime_client_internal::{Client, SyncSettings, SyncState, SyncStatus};
use dokime_runtime::{PlacementSettings, PluginProcess};
use harmos_protocol::host::{PluginPlacement, PluginValue};
use harmos_protocol::model::{SettingValue, SettingValues, setting_value};
use plugin_fabric::{AUTHORITY, CLIENT_ID, CLIENT_SECRET, IDENTIFIER, STORE_URL, TENANT};

/* === Constants === */

/// The Local Fabric Stand-In's Lakehouse Folder, Tenant and App, as `plugins/sidecars/fabric/standin` Serves Them.
const STORE: &str = "Testing/Results.Lakehouse/Files/dokime";
const TENANT_DOMAIN: &str = "contoso.com";
const APP: &str = "dokime";
/// The Stand-In Grants Any Client Secret, as an Unattended Lab Machine Would Sign In.
const SECRET: &str = "soak";
const INTERVAL_MS: u64 = 10_000;

/* === Public Functions === */

/// The Run's Own Folder in the Stand-In's Lakehouse, So Its First Round Never Imports Earlier Runs and Each Soak Measures Its Own Sync.
pub fn store(endpoint: &str, run: &str) -> String {
    format!("{endpoint}/{STORE}/soak/{run}")
}

/// Start the Fabric Plugin, Point It at `store` in the Stand-In and Turn Sync On; Refuses When the Stand-In Is Not Listening.
pub async fn start(
    client: &Client, placement: &PlacementSettings, executable: &Path, endpoint: &str, store: &str,
) -> Result<PluginProcess> {
    let address = endpoint.trim_start_matches("http://").trim_end_matches('/');
    if TcpStream::connect(address).await.is_err() {
        return Err(format!(
            "Sync: Start the Fabric Stand-In at {endpoint} (docker compose -f plugins/sidecars/fabric/standin/compose.yaml up -d) or Pass --no-sync"
        )
        .into());
    }
    let plugin = PluginProcess::start(executable, true, placement).await?;
    let entry = client
        .plugins
        .create(
            IDENTIFIER,
            PluginPlacement {
                kind: Some(plugin_placement(plugin.endpoint())),
            },
            PluginValue { enabled: true },
        )
        .await?
        .entry
        .ok_or("Admit Fabric Plugin: Return Its Entry")?;
    ready(client, entry).await?;

    // The Same Settings a Tester Enters for the Stand-In, and an App Secret Instead of an Interactive Sign-In
    let text = |value: String| SettingValue {
        value: Some(setting_value::Value::Text(value)),
    };
    let values = SettingValues {
        values: HashMap::from([
            (STORE_URL.to_owned(), text(store.into())),
            (TENANT.to_owned(), text(TENANT_DOMAIN.into())),
            (CLIENT_ID.to_owned(), text(APP.into())),
            (AUTHORITY.to_owned(), text(endpoint.into())),
        ]),
    };
    let current = client.plugins.settings.list(IDENTIFIER).await?;
    client.plugins.settings.set(IDENTIFIER, values, current.revision).await?;
    let secret = SecretWritable {
        metadata: Some(Metadata {
            identifier: CLIENT_SECRET.into(),
            label: "Fabric App Secret".into(),
            ..Default::default()
        }),
        value: Some(SECRET.into()),
    };
    let generation = client.secrets.list().await?.generation;
    client.secrets.set(CLIENT_SECRET, secret, generation.to_be_bytes().to_vec()).await?;
    let settings = client.settings.get().await?;
    let value = dokime_client_internal::ApplicationSettings {
        sync: Some(SyncSettings {
            plugin: IDENTIFIER.into(),
            interval_ms: INTERVAL_MS,
        }),
        ..settings.value.unwrap_or_default()
    };
    client.settings.set(value, settings.revision).await?;
    Ok(plugin)
}

/// The Host's Sync Status, or None When the Overview Read Fails.
pub async fn status(client: &Client) -> Option<SyncStatus> {
    client.backend.overview.get().await.ok().and_then(|response| response.overview).and_then(|overview| overview.sync)
}

/// Whether a Round Failed Most Recently.
pub fn failed(status: &SyncStatus) -> bool {
    status.state == SyncState::Failed as i32
}

/* === Private Functions === */

/* === Tests === */
