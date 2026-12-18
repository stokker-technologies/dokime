/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Interactive Microsoft Sign-In: the Browser on This Machine, or a Code Entered on Another Device

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::sync::{Arc, Mutex};
use std::time::Duration;

// Third Party Imports
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

// Local Imports
use crate::entra::{encode, unavailable};
use dokime::pages::PluginActionReply;
use dokime::{Error, Result};

/* === Constants === */

/// What a Tester's Sign-In Asks For: OneLake Access, a Refresh Token and Who Signed In.
pub const SCOPE: &str = "openid profile offline_access https://storage.azure.com/.default";
/// How Long a Started Sign-In Waits for the Tester.
const PATIENCE: Duration = Duration::from_secs(10 * 60);
/// The Page the Browser Shows Once the Sign-In Returns to Dokime.
const RETURNED: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><title>Dokime</title></head>\
<body style=\"font-family: system-ui, sans-serif; margin: 4rem;\"><h1>Signed in to Microsoft Fabric</h1>\
<p>You can close this tab and return to Dokime.</p></body></html>";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The Entra App a Tester Signs In Through.
#[derive(Clone, Debug)]
pub struct App {
    pub authority: String,
    pub tenant: String,
    pub client_id: String,
}

/// A Finished Sign-In, Waiting to Be Saved Into Secret Storage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub refresh_token: String,
    pub name: String,
}

/// The One Sign-In in Progress; Starting Another Abandons It.
#[derive(Default)]
pub struct Sessions {
    current: Arc<Mutex<Current>>,
}

#[derive(Default)]
struct Current {
    progress: Progress,
    task: Option<JoinHandle<()>>,
    generation: u64,
}

#[derive(Deserialize)]
struct Granted {
    #[serde(default)]
    refresh_token: String,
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

#[derive(Deserialize)]
struct DeviceCode {
    device_code: String,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
    #[serde(default = "five")]
    interval: u64,
}

#[derive(Deserialize, Default)]
struct Claims {
    #[serde(default)]
    preferred_username: String,
    #[serde(default)]
    name: String,
}

/* === Enums === */

/// What Entra Answered a Form With: What Was Asked For, or (While a Code Sign-In Is Unfinished) to Keep Waiting.
enum Answer {
    Granted(Vec<u8>),
    Wait { slower: bool },
}

/// Where the Current Sign-In Stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Progress {
    #[default]
    Idle,
    /// Waiting for the Tester, With What They Still Have to Do.
    Waiting(String),
    Signed(Account),
    Failed(String),
}

/* === Traits === */

/* === Implementations === */

impl Answer {
    fn granted(self) -> Result<Vec<u8>> {
        match self {
            Self::Granted(body) => Ok(body),
            Self::Wait { .. } => Err(Error::Invalid("Sign In to Microsoft Fabric Again: Microsoft Entra Is Still Waiting".into())),
        }
    }
}

impl Sessions {
    /// Sign In in the Browser on This Machine; Entra Returns to a Loopback Address the Plugin Listens On.
    pub async fn browser(&self, http: &reqwest::Client, app: &App) -> Result<PluginActionReply> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|source| unavailable(format!("Sign In to Microsoft Fabric: Listen for the Browser: {source}")))?;
        let port = listener.local_addr().map_err(|source| unavailable(format!("Sign In to Microsoft Fabric: {source}")))?.port();
        let redirect = format!("http://localhost:{port}");
        let verifier = random(32)?;
        let state = random(16)?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let query = [
            ("client_id", app.client_id.as_str()),
            ("response_type", "code"),
            ("redirect_uri", redirect.as_str()),
            ("response_mode", "query"),
            ("scope", SCOPE),
            ("state", state.as_str()),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("prompt", "select_account"),
        ];
        let open_url = format!("{}?{}", endpoint(app, "authorize"), form(&query));
        let (http, app) = (http.clone(), app.clone());
        let hint = "Finish signing in in your browser".to_owned();
        self.start(hint.clone(), async move {
            let code = returned(&listener, &state).await?;
            let fields = [
                ("client_id", app.client_id.as_str()),
                ("grant_type", "authorization_code"),
                ("code", code.as_str()),
                ("redirect_uri", redirect.as_str()),
                ("code_verifier", verifier.as_str()),
                ("scope", SCOPE),
            ];
            account(post(&http, &endpoint(&app, "token"), &fields).await?.granted()?)
        });
        Ok(PluginActionReply { open_url, message: hint })
    }

    /// Sign In on Any Device With a Short Code, for a Dokime Whose Plugins Run on Another Machine.
    pub async fn device(&self, http: &reqwest::Client, app: &App) -> Result<PluginActionReply> {
        let fields = [("client_id", app.client_id.as_str()), ("scope", SCOPE)];
        let issued: DeviceCode = serde_json::from_slice(&post(http, &endpoint(app, "devicecode"), &fields).await?.granted()?)
            .map_err(|source| unavailable(format!("Sign In to Microsoft Fabric: Read the Sign-In Code: {source}")))?;
        let reply = PluginActionReply {
            open_url: issued.verification_uri.clone(),
            message: format!("Enter the code {} at {} to finish signing in", issued.user_code, issued.verification_uri),
        };
        let (http, app) = (http.clone(), app.clone());
        self.start(reply.message.clone(), async move {
            let mut interval = Duration::from_secs(issued.interval.max(1));
            let deadline = tokio::time::Instant::now() + Duration::from_secs(issued.expires_in);
            loop {
                tokio::time::sleep(interval).await;
                if tokio::time::Instant::now() > deadline {
                    return Err(Error::Invalid("Sign In to Microsoft Fabric Again: The Sign-In Code Expired".into()));
                }
                let fields = [
                    ("client_id", app.client_id.as_str()),
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                    ("device_code", issued.device_code.as_str()),
                ];
                match post(&http, &endpoint(&app, "token"), &fields).await? {
                    Answer::Granted(body) => return account(body),
                    Answer::Wait { slower } if slower => interval += Duration::from_secs(5),
                    Answer::Wait { .. } => {}
                }
            }
        });
        Ok(reply)
    }

    /// Where the Current Sign-In Stands.
    pub fn progress(&self) -> Progress {
        self.lock().progress.clone()
    }

    /// Take a Finished Sign-In So It Is Saved Exactly Once.
    pub fn take_signed(&self) -> Option<Account> {
        let mut current = self.lock();
        match &current.progress {
            Progress::Signed(account) => {
                let account = account.clone();
                current.progress = Progress::Idle;
                Some(account)
            }
            _ => None,
        }
    }

    /// Abandon Any Sign-In in Progress.
    pub fn reset(&self) {
        let mut current = self.lock();
        if let Some(task) = current.task.take() {
            task.abort();
        }
        current.generation += 1;
        current.progress = Progress::Idle;
    }

    fn start(&self, hint: String, sign_in: impl Future<Output = Result<Account>> + Send + 'static) {
        let mut current = self.lock();
        if let Some(task) = current.task.take() {
            task.abort();
        }
        current.generation += 1;
        current.progress = Progress::Waiting(hint);
        let (generation, shared) = (current.generation, Arc::clone(&self.current));
        current.task = Some(tokio::spawn(async move {
            let progress = match tokio::time::timeout(PATIENCE, sign_in).await {
                Ok(Ok(account)) => Progress::Signed(account),
                Ok(Err(error)) => Progress::Failed(error.to_string()),
                Err(_) => Progress::Failed("Sign In to Microsoft Fabric Again: The Sign-In Was Not Finished in Time".into()),
            };
            let mut current = shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            // A Sign-In Started Since Then Owns the Page Now.
            if current.generation == generation {
                current.progress = progress;
                current.task = None;
            }
        }));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Current> {
        self.current.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn five() -> u64 {
    5
}

fn endpoint(app: &App, action: &str) -> String {
    format!("{}/{}/oauth2/v2.0/{action}", app.authority.trim_end_matches('/'), app.tenant)
}

fn form(fields: &[(&str, &str)]) -> String {
    fields.iter().map(|(name, value)| format!("{name}={}", encode(value))).collect::<Vec<_>>().join("&")
}

/// A Random URL-Safe Value of `bytes` Bytes, Such as a PKCE Verifier.
fn random(bytes: usize) -> Result<String> {
    let mut buffer = vec![0; bytes];
    rustls::crypto::aws_lc_rs::default_provider()
        .secure_random
        .fill(&mut buffer)
        .map_err(|_| Error::Invalid("Sign In to Microsoft Fabric: Draw a Random Value".into()))?;
    Ok(URL_SAFE_NO_PAD.encode(buffer))
}

/// Post a Form to Entra.
async fn post(http: &reqwest::Client, url: &str, fields: &[(&str, &str)]) -> Result<Answer> {
    let response = http
        .post(url)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(form(fields))
        .send()
        .await
        .map_err(|source| unavailable(format!("Sign In to Microsoft Fabric: Reach Microsoft Entra: {source}")))?;
    let status = response.status();
    let bytes = response.bytes().await.map_err(|source| unavailable(format!("Sign In to Microsoft Fabric: {source}")))?.to_vec();
    if status.is_success() {
        return Ok(Answer::Granted(bytes));
    }
    let refused = serde_json::from_slice::<Refused>(&bytes).unwrap_or(Refused {
        error: status.to_string(),
        error_description: String::new(),
    });
    match refused.error.as_str() {
        "authorization_pending" => return Ok(Answer::Wait { slower: false }),
        "slow_down" => return Ok(Answer::Wait { slower: true }),
        _ => {}
    }
    Err(Error::Invalid(format!(
        "Sign In to Microsoft Fabric Again: Microsoft Entra Refused the Sign-In ({}{}{})",
        refused.error,
        if refused.error_description.is_empty() { "" } else { ": " },
        refused.error_description.lines().next().unwrap_or_default()
    )))
}

/// The Account a Token Response Signed In, With the Refresh Token to Save.
fn account(body: Vec<u8>) -> Result<Account> {
    let granted: Granted =
        serde_json::from_slice(&body).map_err(|source| unavailable(format!("Sign In to Microsoft Fabric: Read the Sign-In: {source}")))?;
    if granted.refresh_token.is_empty() {
        return Err(Error::Invalid("Sign In to Microsoft Fabric: Allow Dokime to Stay Signed In (offline_access)".into()));
    }
    Ok(Account {
        refresh_token: granted.refresh_token,
        name: name(&granted.id_token),
    })
}

/// Who an ID Token Names, Read Without Verifying It: It Only Labels the Page, It Never Grants Access.
pub(crate) fn name(id_token: &str) -> String {
    let claims = id_token
        .split('.')
        .nth(1)
        .and_then(|payload| URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok())
        .and_then(|payload| serde_json::from_slice::<Claims>(&payload).ok())
        .unwrap_or_default();
    if claims.preferred_username.is_empty() { claims.name } else { claims.preferred_username }
}

/// Wait for the Browser to Return to the Loopback Address, and Answer It With a Page Saying So.
async fn returned(listener: &TcpListener, state: &str) -> Result<String> {
    loop {
        let (mut stream, _) = listener
            .accept()
            .await
            .map_err(|source| unavailable(format!("Sign In to Microsoft Fabric: Hear From the Browser: {source}")))?;
        let mut request = Vec::new();
        let mut buffer = [0; 4096];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") && request.len() < 64 * 1024 {
            match stream.read(&mut buffer).await {
                Ok(0) | Err(_) => break,
                Ok(read) => request.extend_from_slice(&buffer[..read]),
            }
        }
        let line = String::from_utf8_lossy(&request).lines().next().unwrap_or_default().to_owned();
        let target = line.split(' ').nth(1).unwrap_or_default();
        let query = target.split_once('?').map(|(_, query)| query).unwrap_or_default();
        let field = |name: &str| {
            query.split('&').find_map(|pair| pair.split_once('=').filter(|(key, _)| *key == name).map(|(_, value)| decode(value)))
        };
        // The Browser Also Asks for a Favicon; Only the Sign-In's Own Return Settles It.
        if field("state").as_deref() != Some(state) {
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await;
            continue;
        }
        let page = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{RETURNED}",
            RETURNED.len()
        );
        let _ = stream.write_all(page.as_bytes()).await;
        if let Some(code) = field("code") {
            return Ok(code);
        }
        let error = field("error_description").or_else(|| field("error")).unwrap_or_default();
        return Err(Error::Invalid(format!(
            "Sign In to Microsoft Fabric Again: {}",
            error.lines().next().unwrap_or("The Sign-In Was Cancelled")
        )));
    }
}

/// Decode One Percent-Encoded Query Value.
fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => decoded.push(b' '),
            b'%' if index + 2 < bytes.len() => {
                match u8::from_str_radix(std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("zz"), 16) {
                    Ok(byte) => {
                        decoded.push(byte);
                        index += 2;
                    }
                    Err(_) => decoded.push(b'%'),
                }
            }
            byte => decoded.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{decode, name};
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

    #[test]
    fn query_values_are_decoded() {
        assert_eq!(decode("a%2Fb+c%3D"), "a/b c=");
        assert_eq!(decode("100%"), "100%");
    }

    #[test]
    fn the_signed_in_account_is_read_from_the_id_token() {
        let payload = URL_SAFE_NO_PAD.encode(br#"{"preferred_username":"tester@contoso.com","name":"Tester"}"#);
        assert_eq!(name(&format!("header.{payload}.signature")), "tester@contoso.com");
        assert_eq!(name("not a token"), "");
    }
}
