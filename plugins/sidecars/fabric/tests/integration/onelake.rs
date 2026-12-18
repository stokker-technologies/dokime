/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// The Shared Store's ADLS Gen2 Calls Against the Fabric Stand-In

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::sync::{Arc, Mutex};

// Third Party Imports
use tokio::net::TcpListener;

// Local Imports
use dokime::Result;
use plugin_fabric::entra::{Credential, SignIn, Tokens};
use plugin_fabric::onelake::{Folder, Location};
use plugin_fabric_standin::Lake;

/* === Constants === */

const WORKSPACE: &str = "Testing";
const DIRECTORY: &str = "Results.Lakehouse/Files/dokime";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

async fn serve(lake: Arc<Mutex<Lake>>) -> std::io::Result<String> {
    plugin_fabric_standin::serve(lake, TcpListener::bind("127.0.0.1:0").await?)
}

fn sign_in(origin: &str, credential: Credential) -> SignIn {
    SignIn {
        authority: origin.into(),
        tenant: "contoso".into(),
        client_id: "dokime-app".into(),
        credential,
    }
}

/* === Tests === */

#[tokio::test]
async fn the_shared_store_writes_lists_reads_renames_and_deletes_on_onelake() -> Result<()> {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let lake = Arc::new(Mutex::new(Lake::default()));
    lake.lock().unwrap().remember("tester-refresh", "tester@contoso.com");
    let origin = serve(lake.clone()).await?;
    let (http, tokens) = (reqwest::Client::new(), Tokens::default());
    let location = Location::parse(&format!("{origin}/{WORKSPACE}/{DIRECTORY}"))?;
    let sign_in = sign_in(&origin, Credential::Tester { refresh_token: "tester-refresh".into() });
    let folder = Folder {
        http: &http,
        tokens: &tokens,
        sign_in: &sign_in,
        location: &location,
    };

    // A Partial File Is Written in Chunks, Then Revealed Whole Under Its Name
    folder.write("bench/executions/a.zip.partial", 0, b"hello ".to_vec(), false).await?;
    folder.write("bench/executions/a.zip.partial", 6, b"world".to_vec(), true).await?;
    folder.rename("bench/executions/a.zip.partial", "bench/executions/a.zip").await?;
    folder.write("bench/ledger.binpb", 0, b"ledger".to_vec(), true).await?;
    folder.write("desk/ledger.binpb", 0, Vec::new(), true).await?;

    // Listing Follows Continuations and Keeps Only the Prefix Asked For
    let mut listed = Vec::new();
    let mut token = String::new();
    loop {
        let page = folder.list("bench/", &token).await?;
        listed.extend(page.files.into_iter().map(|file| (file.path, file.length, file.modified.map(|at| at.seconds))));
        if page.next_page_token.is_empty() {
            break;
        }
        token = page.next_page_token;
    }
    assert_eq!(
        listed,
        [("bench/executions/a.zip".to_owned(), 11, Some(1_797_141_600)), ("bench/ledger.binpb".to_owned(), 6, Some(1_797_141_600))]
    );
    assert_eq!(folder.list("", "").await?.next_page_token, "1", "the whole store lists from its root");
    assert!(folder.list("nobody/", "").await?.files.is_empty(), "a host that never wrote has no folder");

    // Ranges Read Back the Exact Bytes, and Past the End Reads Nothing
    assert_eq!(folder.read("bench/executions/a.zip", 0, 5).await?, b"hello");
    assert_eq!(folder.read("bench/executions/a.zip", 6, 100).await?, b"world");
    assert!(folder.read("bench/executions/a.zip", 11, 100).await?.is_empty());

    // Deleting Twice Succeeds
    folder.delete("bench/executions/a.zip").await?;
    folder.delete("bench/executions/a.zip").await?;
    assert!(!lake.lock().unwrap().files.keys().any(|name| name.ends_with("a.zip")));

    // One Sign-In Served Every Call, as the Tester, for OneLake
    let lake = lake.lock().unwrap();
    assert_eq!(lake.grants.len(), 1);
    assert!(lake.grants[0].contains("grant_type=refresh_token") && lake.grants[0].contains("refresh_token=tester-refresh"));
    assert!(lake.grants[0].contains("client_id=dokime-app") && lake.grants[0].contains("storage.azure.com"));
    Ok(())
}

#[tokio::test]
async fn a_refused_token_signs_in_again_once() -> Result<()> {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let lake = Arc::new(Mutex::new(Lake::default()));
    let origin = serve(lake.clone()).await?;
    let (http, tokens) = (reqwest::Client::new(), Tokens::default());
    let location = Location::parse(&format!("{origin}/{WORKSPACE}/{DIRECTORY}"))?;
    let sign_in = sign_in(&origin, Credential::ServicePrincipal { secret: "lab-secret".into() });
    let folder = Folder {
        http: &http,
        tokens: &tokens,
        sign_in: &sign_in,
        location: &location,
    };
    folder.write("lab/ledger.binpb", 0, b"one".to_vec(), true).await?;

    // OneLake Stops Accepting the Token Before It Expires; the Next Call Signs In Again and Succeeds
    let first = lake.lock().unwrap().issued[0].clone();
    lake.lock().unwrap().revoked = Some(first);
    assert_eq!(folder.read("lab/ledger.binpb", 0, 10).await?, b"one");
    let grants = lake.lock().unwrap().grants.clone();
    assert_eq!(grants.len(), 2);
    assert!(grants.iter().all(|grant| grant.contains("grant_type=client_credentials") && grant.contains("client_secret=lab-secret")));

    // Paths That Could Leave the Folder Are Refused Before Any Call
    assert!(folder.write("../other/ledger.binpb", 0, Vec::new(), true).await.is_err());
    Ok(())
}
