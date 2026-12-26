/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Microsoft Entra Sign-In: OneLake Access Tokens for a Tester or a Lab Machine

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;
use std::time::{Duration, Instant};

// Third Party Imports
use serde::Deserialize;
use tokio::sync::Mutex;

// Local Imports
use dokime::{Error, Result};

/* === Constants === */

/// The Audience OneLake Accepts Tokens For.
pub const ONELAKE: &str = "https://storage.azure.com/.default";
/// The Audience the Fabric REST API Accepts Tokens For.
pub const FABRIC: &str = "https://api.fabric.microsoft.com/.default";
/// A Token Is Renewed This Long Before It Expires, So No Call Starts With One About to Lapse.
const MARGIN: Duration = Duration::from_secs(120);

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Where and as Whom to Sign In.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignIn {
    /// The Entra Endpoint, Normally `https://login.microsoftonline.com`.
    pub authority: String,
    pub tenant: String,
    pub client_id: String,
    pub credential: Credential,
}

/// Issues Access Tokens and Keeps the Current One per Audience Until Shortly Before It Expires.
#[derive(Default)]
pub struct Tokens {
    current: Mutex<HashMap<&'static str, Issued>>,
}

struct Issued {
    sign_in: SignIn,
    token: String,
    expires: Instant,
    account: String,
}

#[derive(Deserialize)]
struct Granted {
    access_token: String,
    expires_in: u64,
    #[serde(default)]
    id_token: String,
}

#[derive(Deserialize)]
struct Refused {
    #[serde(default)]
    error: String,
    #[serde(default)]
    error_description: String,
}

/* === Enums === */

/// How the Machine Proves Who It Is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Credential {
    /// A Tester's Own Account, Through the Refresh Token Their Sign-In Saved.
    Tester { refresh_token: String },
    /// An Unattended Lab Machine's App Registration Secret.
    ServicePrincipal { secret: String },
}

/* === Traits === */

/* === Implementations === */

impl Tokens {
    /// A Valid Access Token for `audience` as `sign_in`, Reusing the Current One While It Lasts.
    pub async fn token(&self, http: &reqwest::Client, sign_in: &SignIn, audience: &'static str) -> Result<String> {
        Ok(self.issue(http, sign_in, audience).await?.0)
    }

    /// Who the Current Sign-In Is, Renewing Its OneLake Token If Needed; Empty for a Lab Machine's App Secret.
    pub async fn account(&self, http: &reqwest::Client, sign_in: &SignIn) -> Result<String> {
        Ok(self.issue(http, sign_in, ONELAKE).await?.1)
    }

    async fn issue(&self, http: &reqwest::Client, sign_in: &SignIn, audience: &'static str) -> Result<(String, String)> {
        let mut current = self.current.lock().await;
        if let Some(issued) = current.get(audience).filter(|issued| &issued.sign_in == sign_in && issued.expires > Instant::now()) {
            return Ok((issued.token.clone(), issued.account.clone()));
        }
        let granted = request(http, sign_in, audience).await?;
        // A Rotated Refresh Token Is Not Kept: the One the Tester's Sign-In Saved Stays Valid Until It Is Revoked.
        let account = crate::signin::name(&granted.id_token);
        current.insert(
            audience,
            Issued {
                sign_in: sign_in.clone(),
                token: granted.access_token.clone(),
                expires: Instant::now() + Duration::from_secs(granted.expires_in).saturating_sub(MARGIN),
                account: account.clone(),
            },
        );
        Ok((granted.access_token, account))
    }

    /// Forget the Current Tokens, Such as After OneLake Refused One.
    pub async fn forget(&self) {
        self.current.lock().await.clear();
    }
}

/* === Public Functions === */

/* === Private Functions === */

async fn request(http: &reqwest::Client, sign_in: &SignIn, audience: &str) -> Result<Granted> {
    let url = format!("{}/{}/oauth2/v2.0/token", sign_in.authority.trim_end_matches('/'), sign_in.tenant);
    // A Tester's Refresh Token Redeems a Token for Any Audience Their Sign-In Consented To.
    let scope = format!("openid profile offline_access {audience}");
    let mut fields = vec![("client_id", sign_in.client_id.as_str())];
    match &sign_in.credential {
        Credential::Tester { refresh_token } => {
            fields.extend([("grant_type", "refresh_token"), ("refresh_token", refresh_token), ("scope", scope.as_str())]);
        }
        Credential::ServicePrincipal { secret } => {
            fields.extend([("grant_type", "client_credentials"), ("client_secret", secret), ("scope", audience)]);
        }
    }
    let body = fields.iter().map(|(name, value)| format!("{name}={}", encode(value))).collect::<Vec<_>>().join("&");
    let response = http
        .post(url)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .map_err(|source| unavailable(format!("Sign In to Microsoft Fabric: Reach Microsoft Entra: {source}")))?;
    let status = response.status();
    let bytes = response.bytes().await.map_err(|source| unavailable(format!("Sign In to Microsoft Fabric: {source}")))?;
    if !status.is_success() {
        let refused = serde_json::from_slice::<Refused>(&bytes).unwrap_or(Refused {
            error: status.to_string(),
            error_description: String::new(),
        });
        return Err(Error::Invalid(format!(
            "Sign In to Microsoft Fabric Again: Microsoft Entra Refused the Sign-In ({}{}{})",
            refused.error,
            if refused.error_description.is_empty() { "" } else { ": " },
            refused.error_description.lines().next().unwrap_or_default()
        )));
    }
    serde_json::from_slice(&bytes).map_err(|source| unavailable(format!("Sign In to Microsoft Fabric: Read the Token: {source}")))
}

/// Encode One Form Value.
pub(crate) fn encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => encoded.push(byte as char),
            b' ' => encoded.push('+'),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// A Failure Worth Retrying Once the Network or Service Recovers.
pub(crate) fn unavailable(message: String) -> Error {
    Error::Io(std::io::Error::other(message))
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::encode;

    #[test]
    fn form_values_are_percent_encoded() {
        assert_eq!(encode("a b/c+d=e"), "a+b%2Fc%2Bd%3De");
        assert_eq!(encode("https://storage.azure.com/.default"), "https%3A%2F%2Fstorage.azure.com%2F.default");
    }
}
