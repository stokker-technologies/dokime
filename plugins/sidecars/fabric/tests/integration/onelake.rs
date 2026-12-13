/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// The Shared Store's ADLS Gen2 Calls Against an In-Process Fake of OneLake and Microsoft Entra

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

// Third Party Imports
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

// Local Imports
use dokime::Result;
use plugin_fabric::entra::{Credential, SignIn, Tokens};
use plugin_fabric::onelake::{Folder, Location};

/* === Constants === */

const WORKSPACE: &str = "Testing";
const DIRECTORY: &str = "Results.Lakehouse/Files/dokime";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// What the Fake Holds: Each File's Visible and Appended Bytes, the Tokens It Issued and Which It Still Accepts.
#[derive(Default)]
struct Lake {
    files: BTreeMap<String, File>,
    issued: Vec<String>,
    grants: Vec<String>,
    revoked: Option<String>,
}

#[derive(Default)]
struct File {
    visible: Vec<u8>,
    appended: Vec<u8>,
}

struct Request {
    method: String,
    path: String,
    query: BTreeMap<String, String>,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/// Serve Entra's Token Endpoint and the ADLS Gen2 File Calls the Store Makes, Until the Test Ends.
async fn serve(lake: Arc<Mutex<Lake>>) -> std::io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", listener.local_addr()?);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let lake = lake.clone();
            tokio::spawn(async move {
                let (reader, mut writer) = stream.into_split();
                let mut reader = BufReader::new(reader);
                while let Ok(Some(request)) = read(&mut reader).await {
                    let (status, headers, body) = answer(&lake, request);
                    let mut head = format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\n", body.len());
                    for (name, value) in headers {
                        head.push_str(&format!("{name}: {value}\r\n"));
                    }
                    head.push_str("\r\n");
                    if writer.write_all(head.as_bytes()).await.is_err() || writer.write_all(&body).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    Ok(origin)
}

async fn read(reader: &mut BufReader<tokio::net::tcp::OwnedReadHalf>) -> std::io::Result<Option<Request>> {
    let mut line = String::new();
    if reader.read_line(&mut line).await? == 0 {
        return Ok(None);
    }
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or_default().to_owned(), parts.next().unwrap_or_default().to_owned());
    let mut headers = BTreeMap::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).await?;
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let length = headers.get("content-length").and_then(|length| length.parse().ok()).unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await?;
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let query = query.split('&').filter_map(|pair| pair.split_once('=')).map(|(name, value)| (name.to_owned(), decode(value))).collect();
    Ok(Some(Request {
        method,
        path: path.to_owned(),
        query,
        headers,
        body,
    }))
}

fn answer(lake: &Mutex<Lake>, request: Request) -> (&'static str, Vec<(&'static str, String)>, Vec<u8>) {
    let mut lake = lake.lock().unwrap();
    if request.path.ends_with("/oauth2/v2.0/token") {
        let token = format!("token-{}", lake.issued.len());
        lake.issued.push(token.clone());
        lake.grants.push(String::from_utf8_lossy(&request.body).into_owned());
        return ("200 OK", Vec::new(), format!(r#"{{"access_token":"{token}","expires_in":3600}}"#).into_bytes());
    }
    let bearer = request.headers.get("authorization").and_then(|value| value.strip_prefix("Bearer ")).unwrap_or_default();
    if !lake.issued.iter().any(|token| token == bearer) || lake.revoked.as_deref() == Some(bearer) {
        return ("401 Unauthorized", Vec::new(), Vec::new());
    }
    let file = request.path.trim_start_matches('/').to_owned();
    let query = |name: &str| request.query.get(name).map(String::as_str);
    match (request.method.as_str(), query("resource"), query("action"), query("mode")) {
        ("PUT", Some("file"), _, _) => {
            lake.files.insert(file, File::default());
            ("201 Created", Vec::new(), Vec::new())
        }
        ("PATCH", _, Some("append"), _) => {
            let Some(stored) = lake.files.get_mut(&file) else { return ("404 Not Found", Vec::new(), Vec::new()) };
            if query("position").and_then(|position| position.parse::<usize>().ok()) != Some(stored.appended.len()) {
                return ("400 Bad Request", Vec::new(), b"InvalidFlushPosition".to_vec());
            }
            stored.appended.extend_from_slice(&request.body);
            ("202 Accepted", Vec::new(), Vec::new())
        }
        ("PATCH", _, Some("flush"), _) => {
            let Some(stored) = lake.files.get_mut(&file) else { return ("404 Not Found", Vec::new(), Vec::new()) };
            if query("position").and_then(|position| position.parse::<usize>().ok()) != Some(stored.appended.len()) {
                return ("400 Bad Request", Vec::new(), b"InvalidFlushPosition".to_vec());
            }
            stored.visible = stored.appended.clone();
            ("200 OK", Vec::new(), Vec::new())
        }
        ("PUT", _, _, Some("legacy")) => {
            let source =
                request.headers.get("x-ms-rename-source").map(|source| source.trim_start_matches('/').to_owned()).unwrap_or_default();
            let Some(moved) = lake.files.remove(&source) else { return ("404 Not Found", Vec::new(), Vec::new()) };
            lake.files.insert(file, moved);
            ("201 Created", Vec::new(), Vec::new())
        }
        ("GET", Some("filesystem"), _, _) => {
            let root = format!("{}/{}/", file, query("directory").unwrap_or_default());
            let mut paths = lake
                .files
                .iter()
                .filter(|(name, _)| name.starts_with(&root))
                .map(|(name, stored)| {
                    serde_json::json!({
                        "name": name.strip_prefix(&format!("{file}/")).unwrap(),
                        "contentLength": stored.visible.len().to_string(),
                        "lastModified": "Sun, 13 Dec 2026 06:00:00 GMT",
                    })
                })
                .collect::<Vec<_>>();
            if paths.is_empty() {
                return ("404 Not Found", Vec::new(), b"PathNotFound".to_vec());
            }
            // One Name per Page, So Listing Follows Continuations.
            let start = query("continuation").and_then(|token| token.parse::<usize>().ok()).unwrap_or(0);
            let mut headers = Vec::new();
            if start + 1 < paths.len() {
                headers.push(("x-ms-continuation", (start + 1).to_string()));
            }
            let page = paths.drain(start..=start).collect::<Vec<_>>();
            ("200 OK", headers, serde_json::json!({ "paths": page }).to_string().into_bytes())
        }
        ("GET", None, _, _) => {
            let Some(stored) = lake.files.get(&file) else { return ("404 Not Found", Vec::new(), Vec::new()) };
            let range = request.headers.get("range").and_then(|range| range.strip_prefix("bytes=")).and_then(|range| range.split_once('-'));
            let (start, end) = range
                .and_then(|(start, end)| Some((start.parse::<usize>().ok()?, end.parse::<usize>().ok()?)))
                .unwrap_or((0, usize::MAX - 1));
            if start >= stored.visible.len() {
                return ("416 Range Not Satisfiable", Vec::new(), Vec::new());
            }
            ("206 Partial Content", Vec::new(), stored.visible[start..stored.visible.len().min(end + 1)].to_vec())
        }
        ("DELETE", _, _, _) => match lake.files.remove(&file) {
            Some(_) => ("200 OK", Vec::new(), Vec::new()),
            None => ("404 Not Found", Vec::new(), Vec::new()),
        },
        _ => ("400 Bad Request", Vec::new(), Vec::new()),
    }
}

fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                decoded.push(u8::from_str_radix(&value[index + 1..index + 3], 16).unwrap_or(b'?'));
                index += 3;
            }
            b'+' => {
                decoded.push(b' ');
                index += 1;
            }
            byte => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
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
    let _ = rustls::crypto::ring::default_provider().install_default();
    let lake = Arc::new(Mutex::new(Lake::default()));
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
    let _ = rustls::crypto::ring::default_provider().install_default();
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
    lake.lock().unwrap().revoked = Some("token-0".into());
    assert_eq!(folder.read("lab/ledger.binpb", 0, 10).await?, b"one");
    let grants = lake.lock().unwrap().grants.clone();
    assert_eq!(grants.len(), 2);
    assert!(grants.iter().all(|grant| grant.contains("grant_type=client_credentials") && grant.contains("client_secret=lab-secret")));

    // Paths That Could Leave the Folder Are Refused Before Any Call
    assert!(folder.write("../other/ledger.binpb", 0, Vec::new(), true).await.is_err());
    Ok(())
}
