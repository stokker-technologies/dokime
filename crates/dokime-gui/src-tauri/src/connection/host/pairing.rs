/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Desktop Pairing Files

/* === Imports === */

// Standard Library Imports
use std::path::Path;

// Third Party Imports
use dokime_sdk::Pairing;
use rustls::pki_types::{CertificateDer, pem::PemObject};
use tonic::metadata::{Ascii, MetadataValue};

// Local Imports
use super::Error;

/* === Public Functions === */

/// Reads a `.pair` File the Desktop Can Connect Through.
pub fn read(path: &Path) -> Result<Pairing, Error> {
    let pairing = Pairing::read(path).map_err(|error| Error::Target(error.to_string()))?;
    validate(&pairing)?;
    Ok(pairing)
}

/// The Desktop Connects Over HTTPS Only, So a Pairing Must Pin a Valid Certificate and Carry an Access Key.
pub fn validate(pairing: &Pairing) -> Result<(), Error> {
    pairing.validate().map_err(|error| Error::Target(error.to_string()))?;
    if pairing.endpoints.iter().any(|endpoint| !endpoint.starts_with("https://")) {
        return Err(Error::Target("pairing requires HTTPS endpoints".into()));
    }
    let certificate = pairing.certificate_pem.as_deref().unwrap_or_default();
    let mut roots = rustls::RootCertStore::empty();
    for certificate in CertificateDer::pem_slice_iter(certificate.as_bytes()) {
        let certificate = certificate.map_err(|_| Error::Target("pairing certificate PEM is invalid".into()))?;
        roots.add(certificate).map_err(|_| Error::Target("pairing certificate is invalid".into()))?;
    }
    if roots.is_empty() {
        return Err(Error::Target("pairing has no pinned certificate".into()));
    }
    authorization(pairing)?;
    Ok(())
}

pub fn authorization(pairing: &Pairing) -> Result<MetadataValue<Ascii>, Error> {
    pairing.authorization().ok().flatten().ok_or_else(|| Error::Target("pairing credential is invalid".into()))
}
