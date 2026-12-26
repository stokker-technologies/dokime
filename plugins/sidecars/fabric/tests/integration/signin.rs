/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Interactive Sign-In Against the Fabric Stand-In's Microsoft Entra

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::sync::{Arc, Mutex};
use std::time::Duration;

// Third Party Imports
use tokio::net::TcpListener;

// Local Imports
use dokime::Result;
use plugin_fabric::signin::{Account, App, Progress, Sessions};
use plugin_fabric_standin::Lake;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/// A Stand-In and the App Signing In Through It.
async fn entra() -> Result<(Arc<Mutex<Lake>>, App)> {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let lake = Arc::new(Mutex::new(Lake::default()));
    let authority = plugin_fabric_standin::serve(lake.clone(), TcpListener::bind("127.0.0.1:0").await?)?;
    Ok((
        lake,
        App {
            authority,
            tenant: "contoso.com".into(),
            client_id: "dokime".into(),
        },
    ))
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

fn query(url: &str) -> &str {
    url.split_once('?').map(|(_, query)| query).unwrap_or_default()
}

fn field(url: &str, name: &str) -> String {
    query(url)
        .split('&')
        .find_map(|pair| pair.split_once('=').filter(|(key, _)| *key == name).map(|(_, value)| value.to_owned()))
        .unwrap_or_default()
        .replace("%3A", ":")
        .replace("%2F", "/")
}

fn io(error: reqwest::Error) -> std::io::Error {
    std::io::Error::other(error)
}

/* === Tests === */

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_sign_in_returns_to_the_plugin_and_is_saved_once() -> Result<()> {
    let (lake, app) = entra().await?;
    let (http, sessions) = (reqwest::Client::new(), Sessions::default());
    let reply = sessions.browser(&http, &app).await?;
    assert!(reply.open_url.starts_with(&format!("{}/contoso.com/oauth2/v2.0/authorize?", app.authority)));
    assert_eq!(field(&reply.open_url, "code_challenge_method"), "S256");
    assert!(matches!(sessions.progress(), Progress::Waiting(_)));

    // The Browser's Favicon Request Is Turned Away Without Settling the Sign-In
    let redirect = field(&reply.open_url, "redirect_uri").replace("localhost", "127.0.0.1");
    assert_eq!(http.get(format!("{redirect}/favicon.ico")).send().await.map_err(io)?.status(), 404);

    // The Tester Approves; Entra Sends the Browser Back to the Plugin, Which Proves the Code Is Its Own
    let page = http.get(&reply.open_url).send().await.map_err(io)?.text().await.map_err(io)?;
    assert!(page.contains("Sign In"));
    let approve =
        format!("{}/contoso.com/oauth2/v2.0/authorize/approve?{}&account=tester%40contoso.com", app.authority, query(&reply.open_url));
    let returned = http.get(approve).send().await.map_err(io)?.text().await.map_err(io)?;
    assert!(returned.contains("Signed in to Microsoft Fabric"));

    let Progress::Signed(account) = settled(&sessions).await else { panic!("the sign-in settles signed in") };
    assert_eq!(account.name, "tester@contoso.com");
    assert_eq!(sessions.take_signed(), Some(account));
    assert_eq!(sessions.take_signed(), None, "a finished sign-in is saved exactly once");
    let grants = lake.lock().unwrap().grants.clone();
    assert_eq!(grants.len(), 1);
    assert!(grants[0].contains("grant_type=authorization_code") && grants[0].contains("code_verifier="));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_sign_in_waits_until_the_code_is_entered() -> Result<()> {
    let (lake, app) = entra().await?;
    let (http, sessions) = (reqwest::Client::new(), Sessions::default());
    let reply = sessions.device(&http, &app).await?;
    assert_eq!(reply.open_url, format!("{}/device", app.authority));
    assert_eq!(sessions.progress(), Progress::Waiting(reply.message.clone()), "the page keeps showing the code");

    // Entra Answers "Pending" Until the Tester Enters the Code
    while lake.lock().unwrap().polls == 0 {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(matches!(sessions.progress(), Progress::Waiting(_)));
    let code = reply.message.split_whitespace().nth(3).unwrap_or_default();
    let entered = format!("{}/device/approve?user_code={code}&account=desk%40contoso.com", app.authority);
    assert!(http.get(entered).send().await.map_err(io)?.text().await.map_err(io)?.contains("Signed In"));
    let Progress::Signed(Account { name, .. }) = settled(&sessions).await else { panic!("the sign-in settles signed in") };
    assert_eq!(name, "desk@contoso.com");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_sign_in_abandons_the_previous_one() -> Result<()> {
    let (_, app) = entra().await?;
    let (http, sessions) = (reqwest::Client::new(), Sessions::default());
    let first = sessions.browser(&http, &app).await?;
    sessions.browser(&http, &app).await?;
    let redirect = field(&first.open_url, "redirect_uri").replace("localhost", "127.0.0.1");
    assert!(http.get(format!("{redirect}/?code=late&state={}", field(&first.open_url, "state"))).send().await.is_err());
    sessions.reset();
    assert_eq!(sessions.progress(), Progress::Idle);
    Ok(())
}
