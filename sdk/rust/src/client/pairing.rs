/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Pairing Files

/* === Imports === */

// Standard Library Imports
use std::{collections::HashSet, fs::File, io::Read, path::Path};

// Third Party Imports
use serde::{Deserialize, Serialize};
use tonic::{
    codegen::http::Uri,
    metadata::{Ascii, MetadataValue},
};
use zeroize::{Zeroize, Zeroizing};

// Local Imports
use crate::{Error, Result};

/* === Constants === */

/// The Largest `.pair` File Any Client Reads.
pub const PAIRING_BYTES: usize = 1_048_576;

/* === Structs === */

/// A `.pair` File: Where One Host Listens, Its Pinned Certificate and the Access Key That Proves a Pairing.
///
/// Every field is required. HTTPS endpoints need the pinned certificate; a plain HTTP pairing sets the
/// certificate and key to null.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Pairing {
    pub version: u32,
    pub endpoints: Vec<String>,
    pub backend_identifier: String,
    pub label: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub certificate_pem: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    pub access_key: Option<String>,
}

/* === Implementations === */

impl Pairing {
    pub const VERSION: u32 = 1;

    /// Reads and Validates a `.pair` File.
    pub fn read(path: &Path) -> Result<Self> {
        if path.extension().and_then(|extension| extension.to_str()) != Some("pair") {
            return Err(invalid("Select a .pair File"));
        }
        let mut bytes = Zeroizing::new(Vec::new());
        File::open(path)?.take(PAIRING_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > PAIRING_BYTES {
            return Err(invalid("Export a File Smaller Than 1 MiB"));
        }
        let pairing: Self = serde_json::from_slice(&bytes).map_err(|error| invalid(&format!("Export a Version 1 Pairing: {error}")))?;
        pairing.validate()?;
        Ok(pairing)
    }

    /// The File's Bytes, Refused Above the Limit Every Client Reads.
    pub fn to_bytes(&self) -> Result<Zeroizing<Vec<u8>>> {
        self.validate()?;
        let bytes = Zeroizing::new(serde_json::to_vec_pretty(self).map_err(|error| invalid(&error.to_string()))?);
        if bytes.len() > PAIRING_BYTES {
            return Err(invalid("Export a File Smaller Than 1 MiB"));
        }
        Ok(bytes)
    }

    pub fn validate(&self) -> Result<()> {
        let distinct = self.endpoints.iter().collect::<HashSet<_>>();
        if self.version != Self::VERSION
            || !(1..=32).contains(&self.endpoints.len())
            || distinct.len() != self.endpoints.len()
            || self.backend_identifier.is_empty()
            || self.backend_identifier.len() > 128
            || self.backend_identifier.chars().any(|character| character.is_whitespace() || character.is_control())
            || self.label.trim().is_empty()
            || self.label.len() > 256
            || self.label.chars().any(char::is_control)
            || self
                .access_key
                .as_ref()
                .is_some_and(|key| !(32..=4096).contains(&key.len()) || !key.bytes().all(|byte| (33..=126).contains(&byte)))
        {
            return Err(invalid("Export a Valid Version 1 Pairing With Distinct Endpoints and Valid Identity"));
        }
        for endpoint in &self.endpoints {
            if origin(endpoint)?.scheme_str() == Some("https") && self.certificate_pem.as_deref().is_none_or(str::is_empty) {
                return Err(invalid("Export a Pairing That Pins Its HTTPS Certificate"));
            }
        }
        Ok(())
    }

    /// The Bearer Header Proving This Pairing, If It Carries an Access Key.
    pub fn authorization(&self) -> Result<Option<MetadataValue<Ascii>>> {
        let Some(key) = &self.access_key else { return Ok(None) };
        let mut value: MetadataValue<Ascii> =
            format!("Bearer {key}").parse().map_err(|_| invalid("Export a Pairing With a Valid Access Key"))?;
        value.set_sensitive(true);
        Ok(Some(value))
    }
}

impl std::fmt::Debug for Pairing {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Pairing")
            .field("backend_identifier", &self.backend_identifier)
            .field("label", &self.label)
            .field("endpoints", &self.endpoints)
            .finish_non_exhaustive()
    }
}

impl Drop for Pairing {
    fn drop(&mut self) {
        self.access_key.zeroize();
    }
}

/* === Public Functions === */

/// An HTTP(S) Origin With an Explicit Host and Port, and Nothing After It.
pub(crate) fn origin(selected: &str) -> Result<Uri> {
    let refused = || {
        Error::Invalid(
            "Connect: Supply an HTTP(S) Origin With an Explicit Host and Port, Without Credentials, Path, Query or Fragment".into(),
        )
    };
    if selected.chars().any(|character| character.is_whitespace() || character.is_control()) || selected.contains(['#', '@']) {
        return Err(refused());
    }
    let origin: Uri = selected.parse().map_err(|_| refused())?;
    let authority = origin.authority().ok_or_else(refused)?;
    let suffix = selected.split_once("://").map(|(_, suffix)| suffix).ok_or_else(refused)?;
    if !matches!(origin.scheme_str(), Some("http" | "https"))
        || origin.host().is_none_or(|host| host.is_empty() || host.contains('*'))
        || authority.port_u16().is_none_or(|port| port == 0)
        || suffix != authority.as_str()
    {
        return Err(refused());
    }
    Ok(origin)
}

/* === Private Functions === */

fn invalid(message: &str) -> Error {
    Error::Invalid(format!("Read Pairing: {message}"))
}
