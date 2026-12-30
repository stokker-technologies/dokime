/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Client Connection Configuration

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{num::NonZeroUsize, path::Path, time::Duration};

// Third Party Imports
use tonic::{
    metadata::MetadataMap,
    transport::{Certificate, ClientTlsConfig, Endpoint},
};

// Local Imports
use super::pairing::{Pairing, origin};
use super::{CallOptions, StatusGetOptions};
use crate::{Client, Error, Result, StorageTransferSettings, configuration};
use ::harmos::sdk::ClientSettings;

/* === Constants === */

pub(super) const RECONNECT_TIMEOUT: Duration = Duration::from_secs(600);

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub struct ConnectionSettings {
    pub target: Option<String>,
    pub operator: String,
    pub connect_timeout: Duration,

    /// Watches, Follows and Closing Calls Keep Reopening Until the Host Stays Unreachable This Long.
    pub reconnect_timeout: Duration,

    pub certificate_pem: Option<String>,
    pub access_key: Option<String>,
    pub expected_backend_id: Option<String>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Default for ConnectionSettings {
    fn default() -> Self {
        Self {
            target: None,
            operator: String::new(),
            connect_timeout: Duration::from_secs(30),
            reconnect_timeout: RECONNECT_TIMEOUT,
            certificate_pem: None,
            access_key: None,
            expected_backend_id: None,
        }
    }
}

/* === Public Functions === */

pub async fn connect() -> Result<Client> {
    connect_with(ConnectionSettings::default()).await
}

pub async fn connect_with(settings: ConnectionSettings) -> Result<Client> {
    if settings.connect_timeout.is_zero() {
        return Err(Error::Invalid("Connect: Supply a Positive connect_timeout".into()));
    }
    if settings.reconnect_timeout.is_zero() {
        return Err(Error::Invalid("Connect: Supply a Positive reconnect_timeout".into()));
    }
    let values = configuration::load()?;
    let selected = configuration::resolve("DOKIME_REMOTE", settings.target.as_deref(), &values)?;
    let mut certificate = settings.certificate_pem;
    let mut access_key = settings.access_key;
    let mut identity = settings.expected_backend_id;
    let endpoints = if selected.ends_with(".pair") {
        if certificate.is_some() || access_key.is_some() || identity.is_some() {
            return Err(Error::Invalid("Connect: Use the Pairing File's Complete Authentication Tuple Without Explicit Overrides".into()));
        }
        let pairing = Pairing::read(Path::new(&selected))?;
        certificate = pairing.certificate_pem.clone();
        access_key = pairing.access_key.clone();
        identity = Some(pairing.backend_identifier.clone());
        pairing.endpoints.clone()
    } else {
        let origin = origin(&selected)?;
        if origin.scheme_str() != Some("http") || certificate.is_some() {
            return Err(Error::Invalid("Connect: Use a Direct HTTP Origin or a Pinned HTTPS Pairing File".into()));
        }
        vec![selected]
    };
    let mut metadata = MetadataMap::new();
    if let Some(key) = access_key {
        let value =
            format!("Bearer {key}").parse().map_err(|error| Error::Invalid(format!("Connect: Supply a Valid Access Key: {error}")))?;
        metadata.insert("authorization", value);
    }
    let context = CallOptions { metadata, ..Default::default() };
    let mut failures = Vec::new();
    for selected in endpoints {
        let attempt = async {
            let origin = origin(&selected)?;
            let mut endpoint = Endpoint::from_shared(selected.clone())?.connect_timeout(settings.connect_timeout);
            if origin.scheme_str() == Some("https") {
                let certificate =
                    certificate.as_deref().ok_or_else(|| Error::Invalid("Connect: HTTPS Requires a Pinned Server Certificate".into()))?;
                endpoint = endpoint.tls_config(ClientTlsConfig::new().ca_certificate(Certificate::from_pem(certificate)))?;
            } else if certificate.is_some() {
                return Err(Error::Invalid("Connect: HTTP Cannot Carry a Certificate".into()));
            }
            let channel = endpoint.connect().await?;
            let bounds = ClientSettings::for_storage(
                StorageTransferSettings::default(),
                NonZeroUsize::new(64 * 1024 * 1024).expect("Nonzero Memory Bound"),
            )?;
            let mut client = Client::from_channel(channel, bounds)?;
            client.context = context.clone();
            client.operator = settings.operator.clone();
            client.reconnect_timeout = settings.reconnect_timeout;
            if let Some(expected) = &identity {
                let reply = client.resources.status.get_with(StatusGetOptions { context: context.clone() }).await?;
                let observed = reply.status.and_then(|status| status.identity).map(|identity| identity.host_id);
                if observed.as_deref() != Some(expected) {
                    return Err(Error::Invalid("Connect: Host Identity Differs; Export a Pairing From the Intended Host".into()));
                }
            }
            Ok(client)
        };
        match tokio::time::timeout(settings.connect_timeout, attempt).await {
            Ok(Ok(client)) => return Ok(client),
            Ok(Err(error)) => failures.push(format!("{selected}: {error}")),
            Err(_) => failures.push(format!("{selected}: Connection Budget Expired")),
        }
    }
    Err(Error::Invalid(format!("Connect: {}; Check the Host Listener or Export a New Pairing", failures.join("; "))))
}

/* === Private Functions === */

/* === Tests === */
