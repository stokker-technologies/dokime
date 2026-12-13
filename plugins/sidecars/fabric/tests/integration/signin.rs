/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Interactive Sign-In Against an In-Process Microsoft Entra

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

// Third Party Imports
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

// Local Imports
use dokime::Result;
use plugin_fabric::signin::{Account, App, Progress, Sessions};

/* === Constants === */

const CODE: &str = "returned-code";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// What the Fake Entra Saw: Each Token Form It Was Posted and How Many Device-Code Polls It Answered.
#[derive(Default)]
struct Entra {
    forms: Vec<BTreeMap<String, String>>,
    polls: usize,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/// Serve Entra's Authorize-Code, Device-Code and Token Endpoints Until the Test Ends.
async fn serve(entra: Arc<Mutex<Entra>>) -> std::io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", listener.local_addr()?);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let entra = entra.clone();
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut buffer = [0; 4096];
                loop {
                    let Ok(read) = stream.read(&mut buffer).await else { return };
                    if read == 0 {
                        return;
                    }
                    request.extend_from_slice(&buffer[..read]);
                    let text = String::from_utf8_lossy(&request).into_owned();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                    let length = head
                        .lines()
                        .find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").map(|value| value.trim().to_owned()))
                        .and_then(|value| value.parse::<usize>().ok())
                        .unwrap_or(0);
                    if body.len() < length {
                        continue;
                    }
                    let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
                    let (status, reply) = answer(&entra, &path, body);
                    let response = format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len());
                    let _ = stream.write_all(response.as_bytes()).await;
                    return;
                }
            });
        }
    });
    Ok(origin)
}

fn answer(entra: &Mutex<Entra>, path: &str, body: &str) -> (&'static str, String) {
    let mut entra = entra.lock().unwrap();
    let form: BTreeMap<String, String> = body
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(name, value)| (name.to_owned(), value.replace("%3A", ":").replace("%2F", "/")))
        .collect();
    if path.ends_with("/devicecode") {
        return (
            "200 OK",
            r#"{"device_code":"device","user_code":"ABCD-1234","verification_uri":"https://microsoft.com/devicelogin","expires_in":60,"interval":1}"#.into(),
        );
    }
    entra.forms.push(form.clone());
    let granted = || {
        let claims = URL_SAFE_NO_PAD.encode(br#"{"preferred_username":"tester@contoso.com"}"#);
        format!(r#"{{"access_token":"access","expires_in":3600,"refresh_token":"refresh","id_token":"header.{claims}.signature"}}"#)
    };
    match form.get("grant_type").map(String::as_str) {
        Some("authorization_code") if form.get("code").map(String::as_str) == Some(CODE) && form.contains_key("code_verifier") => {
            ("200 OK", granted())
        }
        Some("urn:ietf:params:oauth:grant-type:device_code") => {
            entra.polls += 1;
            if entra.polls == 1 { ("400 Bad Request", r#"{"error":"authorization_pending"}"#.into()) } else { ("200 OK", granted()) }
        }
        _ => ("400 Bad Request", r#"{"error":"invalid_grant","error_description":"Unexpected Grant"}"#.into()),
    }
}

/// Wait Until the Sign-In Settles.
async fn settled(sessions: &Sessions) -> Progress {
    for _ in 0..100 {
        match sessions.progress() {
            Progress::Waiting(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            settled => return settled,
        }
    }
    sessions.progress()
}

fn query(url: &str, name: &str) -> String {
    url.split_once('?')
        .map(|(_, query)| query)
        .unwrap_or_default()
        .split('&')
        .find_map(|pair| pair.split_once('=').filter(|(key, _)| *key == name).map(|(_, value)| value.to_owned()))
        .unwrap_or_default()
        .replace("%3A", ":")
        .replace("%2F", "/")
}

/* === Tests === */

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_sign_in_returns_to_the_plugin_and_is_saved_once() -> Result<()> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let entra = Arc::new(Mutex::new(Entra::default()));
    let origin = serve(entra.clone()).await?;
    let app = App {
        authority: origin.clone(),
        tenant: "contoso.com".into(),
        client_id: "dokime".into(),
    };
    let (http, sessions) = (reqwest::Client::new(), Sessions::default());
    let reply = sessions.browser(&http, &app).await?;
    assert!(reply.open_url.starts_with(&format!("{origin}/contoso.com/oauth2/v2.0/authorize?")));
    assert_eq!(query(&reply.open_url, "code_challenge_method"), "S256");
    assert!(matches!(sessions.progress(), Progress::Waiting(_)));

    // The Browser's Favicon Request Is Turned Away Without Settling the Sign-In.
    let redirect = query(&reply.open_url, "redirect_uri").replace("localhost", "127.0.0.1");
    let state = query(&reply.open_url, "state");
    let favicon = http.get(format!("{redirect}/favicon.ico")).send().await.map_err(std::io::Error::other)?;
    assert_eq!(favicon.status(), 404);
    let returned = http.get(format!("{redirect}/?code={CODE}&state={state}")).send().await.map_err(std::io::Error::other)?;
    assert!(returned.text().await.map_err(std::io::Error::other)?.contains("Signed in to Microsoft Fabric"));

    let signed = Account {
        refresh_token: "refresh".into(),
        name: "tester@contoso.com".into(),
    };
    assert_eq!(settled(&sessions).await, Progress::Signed(signed.clone()));
    assert_eq!(sessions.take_signed(), Some(signed));
    assert_eq!(sessions.take_signed(), None, "a finished sign-in is saved exactly once");
    let forms = &entra.lock().unwrap().forms;
    assert_eq!(forms.len(), 1);
    assert_eq!(forms[0].get("redirect_uri").map(String::as_str), Some(query(&reply.open_url, "redirect_uri").as_str()));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_sign_in_waits_while_entra_is_pending() -> Result<()> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let entra = Arc::new(Mutex::new(Entra::default()));
    let app = App {
        authority: serve(entra.clone()).await?,
        tenant: "contoso.com".into(),
        client_id: "dokime".into(),
    };
    let (http, sessions) = (reqwest::Client::new(), Sessions::default());
    let reply = sessions.device(&http, &app).await?;
    assert_eq!(reply.open_url, "https://microsoft.com/devicelogin");
    assert!(reply.message.contains("ABCD-1234"));
    assert_eq!(sessions.progress(), Progress::Waiting(reply.message.clone()), "the page keeps showing the code");
    assert!(matches!(settled(&sessions).await, Progress::Signed(Account { ref name, .. }) if name == "tester@contoso.com"));
    assert_eq!(entra.lock().unwrap().polls, 2);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_sign_in_abandons_the_previous_one() -> Result<()> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let entra = Arc::new(Mutex::new(Entra::default()));
    let app = App {
        authority: serve(entra).await?,
        tenant: "contoso.com".into(),
        client_id: "dokime".into(),
    };
    let (http, sessions) = (reqwest::Client::new(), Sessions::default());
    let first = sessions.browser(&http, &app).await?;
    sessions.browser(&http, &app).await?;
    let redirect = query(&first.open_url, "redirect_uri").replace("localhost", "127.0.0.1");
    assert!(http.get(format!("{redirect}/?code={CODE}&state={}", query(&first.open_url, "state"))).send().await.is_err());
    sessions.reset();
    assert_eq!(sessions.progress(), Progress::Idle);
    Ok(())
}
