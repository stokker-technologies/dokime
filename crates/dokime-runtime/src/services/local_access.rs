/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Admit Only the Launching Desktop on Its Private Loopback Listener

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::fmt;
use std::sync::Arc;

// Third Party Imports
use harmos_runtime::grpc::authentication::bearer;
use harmos_runtime::grpc::middleware::{Enter, Invocation, Middleware};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

// Local Imports
use crate::{Error, Result};

/* === Constants === */

const CREDENTIAL_BYTES: usize = 32;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// A Per-Launch Bearer That Every Call on a Private Listener Must Present.
///
/// It lives only in the memory of the process that started the listener, so another process or
/// user on the same PC cannot drive the host through its loopback port.
#[derive(Clone)]
pub struct LocalCredential(Arc<Zeroizing<String>>);

struct Admission {
    digest: [u8; 32],
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl LocalCredential {
    pub(super) fn random() -> Result<Self> {
        let mut bytes = Zeroizing::new([0u8; CREDENTIAL_BYTES]);
        getrandom::fill(bytes.as_mut()).map_err(|error| Error::Invalid(format!("Create Local Credential: {error}")))?;
        let token = bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        Ok(Self(Arc::new(Zeroizing::new(token))))
    }

    /// The `authorization` Metadata Value a Caller Sends; Never Log or Persist It.
    pub fn authorization(&self) -> Zeroizing<String> {
        Zeroizing::new(format!("Bearer {}", self.0.as_str()))
    }

    pub(super) fn admission(&self) -> Arc<dyn Middleware> {
        Arc::new(Admission {
            digest: Sha256::digest(self.0.as_bytes()).into(),
        })
    }
}

impl fmt::Debug for LocalCredential {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("LocalCredential(..)")
    }
}

impl Middleware for Admission {
    fn enter<'a>(&'a self, call: &'a mut Invocation) -> Enter<'a> {
        Box::pin(async move {
            let presented: [u8; 32] = Sha256::digest(bearer(call.metadata()).unwrap_or_default().as_bytes()).into();
            // Compare Every Byte So the Time Taken Does Not Reveal How Much of the Credential Matched.
            let difference = presented.iter().zip(self.digest.iter()).fold(0u8, |difference, (left, right)| difference | (left ^ right));
            if difference == 0 { Ok(()) } else { Err(harmos_runtime::Error::Unauthenticated) }
        })
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_are_random_and_redacted() {
        let first = LocalCredential::random().unwrap();
        let second = LocalCredential::random().unwrap();
        assert_ne!(first.authorization().as_str(), second.authorization().as_str());
        assert_eq!(first.authorization().len(), "Bearer ".len() + CREDENTIAL_BYTES * 2);
        assert_eq!(format!("{first:?}"), "LocalCredential(..)");
    }
}
