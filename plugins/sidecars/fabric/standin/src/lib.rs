/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// A Local Stand-In for OneLake and Microsoft Entra: the File Calls and Sign-Ins the Microsoft Fabric Plugin Makes

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::{fs, io};

// Third Party Imports
use base64::{Engine, engine::general_purpose::STANDARD as BASE64, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

// Local Imports

/* === Constants === */

/// The Modification Time Every Listed File Reports.
const MODIFIED: &str = "Sun, 13 Dec 2026 06:00:00 GMT";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Everything the Stand-In Holds; Tests Read and Change It Directly.
#[derive(Default)]
pub struct Lake {
    /// Each File by `<workspace>/<path>`: What Readers See and What Has Been Appended Since.
    pub files: BTreeMap<String, File>,
    /// Access Tokens Issued, and One OneLake No Longer Accepts.
    pub issued: Vec<String>,
    pub revoked: Option<String>,
    /// The Form Body of Every Token Request.
    pub grants: Vec<String>,
    /// Device-Code Polls Answered.
    pub polls: usize,
    /// Where Visible Files Are Also Kept on Disk, So They Outlive a Restart.
    pub root: Option<PathBuf>,
    /// Each Semantic Model and Report Published Through the Fabric API, by ID.
    pub items: BTreeMap<String, Item>,
    codes: BTreeMap<String, Code>,
    devices: BTreeMap<String, Device>,
    refresh: BTreeMap<String, String>,
    counter: u64,
}

/// A Semantic Model or Report: Its Kind, Workspace and Name, Each Definition Part by Path, and How Many Times It Was
/// Published.
#[derive(Clone, Debug)]
pub struct Item {
    pub kind: String,
    pub workspace: String,
    pub name: String,
    pub parts: BTreeMap<String, serde_json::Value>,
    pub publications: usize,
}

#[derive(Clone, Default)]
pub struct File {
    pub visible: Vec<u8>,
    pub appended: Vec<u8>,
}

struct Code {
    account: String,
    challenge: String,
}

struct Device {
    user_code: String,
    account: Option<String>,
}

struct Request {
    method: String,
    path: String,
    query: BTreeMap<String, String>,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

struct Response {
    status: &'static str,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Lake {
    /// A Stand-In Keeping Its Files Under `root`, With Those Already There.
    pub fn stored(root: &Path) -> io::Result<Self> {
        let mut lake = Self {
            root: Some(root.to_owned()),
            ..Self::default()
        };
        fs::create_dir_all(root)?;
        let mut folders = vec![root.to_owned()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(&folder)? {
                let entry = entry?;
                if entry.file_type()?.is_dir() {
                    folders.push(entry.path());
                    continue;
                }
                let name = entry.path().strip_prefix(root).map_err(io::Error::other)?.to_string_lossy().replace('\\', "/");
                let visible = fs::read(entry.path())?;
                lake.files.insert(name, File { appended: visible.clone(), visible });
            }
        }
        Ok(lake)
    }

    /// Accept `refresh_token` as `account`'s Sign-In, as if They Had Signed In Before.
    pub fn remember(&mut self, refresh_token: &str, account: &str) {
        self.refresh.insert(refresh_token.into(), account.into());
    }

    fn next(&mut self, prefix: &str) -> String {
        self.counter += 1;
        format!("{prefix}-{}", self.counter)
    }

    /// Issue Tokens for `account`; an Empty Account Is a Lab Machine Signing In With the App Secret.
    fn grant(&mut self, account: &str) -> Response {
        let access = self.next("access");
        self.issued.push(access.clone());
        let mut granted = serde_json::json!({ "access_token": access, "token_type": "Bearer", "expires_in": 3600 });
        if !account.is_empty() {
            let refresh = self.next("refresh");
            self.refresh.insert(refresh.clone(), account.to_owned());
            let claims = URL_SAFE_NO_PAD.encode(serde_json::json!({ "preferred_username": account }).to_string());
            granted["refresh_token"] = refresh.into();
            granted["id_token"] = format!("{}.{claims}.stand-in", URL_SAFE_NO_PAD.encode(br#"{"alg":"none"}"#)).into();
        }
        json("200 OK", granted)
    }

    fn keep(&self, name: &str) {
        let (Some(root), Some(file)) = (&self.root, self.files.get(name)) else { return };
        let path = root.join(name);
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, &file.visible);
    }

    fn forget(&self, name: &str) {
        if let Some(root) = &self.root {
            let _ = fs::remove_file(root.join(name));
        }
    }
}

impl Response {
    fn empty(status: &'static str) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }
}

/* === Public Functions === */

/// Serve the Stand-In on `listener` Until the Process Ends; the Returned Origin Is Its Base URL.
pub fn serve(lake: Arc<Mutex<Lake>>, listener: TcpListener) -> io::Result<String> {
    let origin = format!("http://{}", listener.local_addr()?);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let lake = lake.clone();
            tokio::spawn(async move {
                let (reader, mut writer) = stream.into_split();
                let mut reader = BufReader::new(reader);
                while let Ok(Some(request)) = read(&mut reader).await {
                    let close = request.headers.get("connection").is_some_and(|value| value.eq_ignore_ascii_case("close"));
                    let response = answer(&lake, request);
                    let mut head = format!("HTTP/1.1 {}\r\ncontent-length: {}\r\n", response.status, response.body.len());
                    for (name, value) in response.headers {
                        head.push_str(&format!("{name}: {value}\r\n"));
                    }
                    head.push_str("\r\n");
                    if writer.write_all(head.as_bytes()).await.is_err() || writer.write_all(&response.body).await.is_err() || close {
                        break;
                    }
                }
            });
        }
    });
    Ok(origin)
}

/* === Private Functions === */

async fn read(reader: &mut BufReader<tokio::net::tcp::OwnedReadHalf>) -> io::Result<Option<Request>> {
    let mut line = String::new();
    if reader.read_line(&mut line).await? == 0 {
        return Ok(None);
    }
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or_default().to_owned(), parts.next().unwrap_or_default().to_owned());
    let mut headers = BTreeMap::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).await? == 0 {
            return Ok(None);
        }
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
    Ok(Some(Request {
        method,
        path: path.to_owned(),
        query: form(query),
        headers,
        body,
    }))
}

fn answer(lake: &Mutex<Lake>, request: Request) -> Response {
    let mut lake = lake.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let origin = format!("http://{}", request.headers.get("host").map(String::as_str).unwrap_or("localhost"));
    let query = |name: &str| request.query.get(name).cloned().unwrap_or_default();
    // Microsoft Entra: /<tenant>/oauth2/v2.0/<endpoint>, and the Page Where a Sign-In Code Is Entered.
    if let Some((_, endpoint)) = request.path.split_once("/oauth2/v2.0/") {
        return match endpoint {
            "authorize" => page(
                "Sign In to the Fabric Stand-In",
                &format!(
                    "<form action=\"{}/approve\">{}<label>Account <input name=\"account\" value=\"tester@contoso.com\" autofocus></label> \
                     <button>Sign In</button></form>",
                    request.path,
                    ["redirect_uri", "state", "code_challenge"]
                        .map(|name| format!("<input type=\"hidden\" name=\"{name}\" value=\"{}\">", escape(&query(name))))
                        .concat()
                ),
            ),
            "authorize/approve" => {
                let code = lake.next("code");
                lake.codes.insert(
                    code.clone(),
                    Code {
                        account: query("account"),
                        challenge: query("code_challenge"),
                    },
                );
                let location = format!("{}?code={code}&state={}", query("redirect_uri"), encode(&query("state")));
                Response {
                    status: "302 Found",
                    headers: vec![("location", location)],
                    body: Vec::new(),
                }
            }
            "devicecode" => {
                let device_code = lake.next("device");
                let user_code = format!("STAND-{:04}", lake.counter);
                lake.devices.insert(
                    device_code.clone(),
                    Device {
                        user_code: user_code.clone(),
                        account: None,
                    },
                );
                json(
                    "200 OK",
                    serde_json::json!({
                        "device_code": device_code,
                        "user_code": user_code,
                        "verification_uri": format!("{origin}/device"),
                        "expires_in": 900,
                        "interval": 1,
                    }),
                )
            }
            "token" => token(&mut lake, &String::from_utf8_lossy(&request.body)),
            _ => Response::empty("404 Not Found"),
        };
    }
    match request.path.as_str() {
        "/device" => {
            return page(
                "Sign In With a Code",
                "<form action=\"/device/approve\"><label>Code <input name=\"user_code\" autofocus></label> \
                 <label>Account <input name=\"account\" value=\"tester@contoso.com\"></label> <button>Sign In</button></form>",
            );
        }
        "/device/approve" => {
            let (user_code, account) = (query("user_code").trim().to_ascii_uppercase(), query("account"));
            return match lake.devices.values_mut().find(|device| device.user_code == user_code) {
                Some(device) => {
                    device.account = Some(account);
                    page("Signed In", "<p>You can close this tab and return to Dokime.</p>")
                }
                None => page("Unknown Code", "<p>Check the code Dokime shows and try again.</p>"),
            };
        }
        "/" => return page("Fabric Stand-In", "<p>OneLake and Microsoft sign-in stand-in for the Dokime Microsoft Fabric plugin.</p>"),
        _ => {}
    }
    if let Some(path) = request.path.strip_prefix("/v1/") {
        return fabric(&mut lake, &request, &origin, path);
    }
    onelake(&mut lake, &request)
}

/// The Fabric REST Calls the Plugin Makes: Workspaces, Mirrored Databases, Semantic Models and Reports, Each Named by Its
/// Folder in the Lake; Every Change Runs as a Long-Running Operation That Is Already Done.
fn fabric(lake: &mut Lake, request: &Request, origin: &str, path: &str) -> Response {
    let bearer = request.headers.get("authorization").and_then(|value| value.strip_prefix("Bearer ")).unwrap_or_default();
    if !lake.issued.iter().any(|token| token == bearer) || lake.revoked.as_deref() == Some(bearer) {
        return Response::empty("401 Unauthorized");
    }
    let listed = |items: Vec<(String, String)>| {
        let value = items.into_iter().map(|(id, name)| serde_json::json!({ "id": id, "displayName": name })).collect::<Vec<_>>();
        json("200 OK", serde_json::json!({ "value": value }))
    };
    let segments = path.split('/').collect::<Vec<_>>();
    let folders =
        |depth: usize| lake.files.keys().filter_map(|name| name.split('/').nth(depth).map(str::to_owned)).collect::<BTreeSet<_>>();
    match (request.method.as_str(), segments.as_slice()) {
        ("GET", ["workspaces"]) => listed(folders(0).into_iter().map(|name| (name.clone(), name)).collect()),
        ("GET", ["workspaces", workspace, "mirroredDatabases"]) => {
            let databases = lake
                .files
                .keys()
                .filter_map(|name| {
                    name.strip_prefix(&format!("{workspace}/"))?.split('/').next()?.strip_suffix(".MountedRelationalDatabase")
                })
                .map(|name| (format!("{name}.MountedRelationalDatabase"), name.to_owned()))
                .collect::<BTreeSet<_>>();
            listed(databases.into_iter().collect())
        }
        ("GET", ["workspaces", workspace, kind @ ("semanticModels" | "reports")]) => listed(
            lake.items
                .iter()
                .filter(|(_, item)| item.workspace == *workspace && item.kind == *kind)
                .map(|(id, item)| (id.clone(), item.name.clone()))
                .collect(),
        ),
        ("POST", ["workspaces", workspace, kind @ ("semanticModels" | "reports"), rest @ ..]) => {
            let body = serde_json::from_slice::<serde_json::Value>(&request.body).unwrap_or_default();
            let mut parts = BTreeMap::new();
            for part in body["definition"]["parts"].as_array().into_iter().flatten() {
                let decoded = part["payload"].as_str().and_then(|payload| BASE64.decode(payload).ok());
                let Some(value) = decoded.and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok()) else {
                    return text("400 Bad Request", "InvalidDefinitionPart");
                };
                parts.insert(part["path"].as_str().unwrap_or_default().to_owned(), value);
            }
            let required = if *kind == "reports" { "definition.pbir" } else { "model.bim" };
            if !parts.contains_key(required) {
                return text("400 Bad Request", "InvalidDefinition");
            }
            match rest {
                [] => {
                    let id = lake.next(kind);
                    let name = body["displayName"].as_str().unwrap_or_default().to_owned();
                    let item = Item {
                        kind: (*kind).into(),
                        workspace: (*workspace).into(),
                        name,
                        parts,
                        publications: 1,
                    };
                    lake.items.insert(id, item);
                }
                [id, "updateDefinition"] => {
                    let Some(item) = lake.items.get_mut(*id) else { return Response::empty("404 Not Found") };
                    item.parts = parts;
                    item.publications += 1;
                }
                _ => return Response::empty("404 Not Found"),
            }
            let operation = lake.next("operation");
            Response {
                status: "202 Accepted",
                headers: vec![("location", format!("{origin}/v1/operations/{operation}")), ("retry-after", "0".into())],
                body: Vec::new(),
            }
        }
        ("GET", ["operations", _]) => json("200 OK", serde_json::json!({ "status": "Succeeded" })),
        _ => Response::empty("404 Not Found"),
    }
}

fn token(lake: &mut Lake, body: &str) -> Response {
    lake.grants.push(body.to_owned());
    let fields = form(body);
    let field = |name: &str| fields.get(name).cloned().unwrap_or_default();
    let refused =
        |error: &str, description: &str| json("400 Bad Request", serde_json::json!({ "error": error, "error_description": description }));
    match field("grant_type").as_str() {
        "client_credentials" if !field("client_secret").is_empty() => lake.grant(""),
        "refresh_token" => match lake.refresh.get(&field("refresh_token")).cloned() {
            Some(account) => lake.grant(&account),
            None => refused("invalid_grant", "AADSTS70000: The refresh token is unknown to the stand-in. Sign in again."),
        },
        "authorization_code" => {
            let Some(code) = lake.codes.remove(&field("code")) else { return refused("invalid_grant", "The code was already used.") };
            if URL_SAFE_NO_PAD.encode(Sha256::digest(field("code_verifier").as_bytes())) != code.challenge {
                return refused("invalid_grant", "The code verifier does not match the challenge.");
            }
            lake.grant(&code.account)
        }
        "urn:ietf:params:oauth:grant-type:device_code" => {
            lake.polls += 1;
            match lake.devices.get(&field("device_code")).map(|device| device.account.clone()) {
                Some(Some(account)) => {
                    lake.devices.remove(&field("device_code"));
                    lake.grant(&account)
                }
                Some(None) => refused("authorization_pending", "Waiting for the code to be entered."),
                None => refused("expired_token", "The code expired."),
            }
        }
        _ => refused("unsupported_grant_type", "The stand-in does not issue this grant."),
    }
}

/// The ADLS Gen2 File Calls: Create, Append, Flush, Read a Range, List, Rename and Delete.
fn onelake(lake: &mut Lake, request: &Request) -> Response {
    let bearer = request.headers.get("authorization").and_then(|value| value.strip_prefix("Bearer ")).unwrap_or_default();
    if !lake.issued.iter().any(|token| token == bearer) || lake.revoked.as_deref() == Some(bearer) {
        return Response::empty("401 Unauthorized");
    }
    let file = request.path.trim_start_matches('/').to_owned();
    let query = |name: &str| request.query.get(name).map(String::as_str);
    let position = || query("position").and_then(|position| position.parse::<usize>().ok());
    match (request.method.as_str(), query("resource"), query("action"), query("mode")) {
        ("PUT", Some("file"), _, _) => {
            lake.files.insert(file, File::default());
            Response::empty("201 Created")
        }
        ("PATCH", _, Some("append"), _) => {
            let Some(stored) = lake.files.get_mut(&file) else { return Response::empty("404 Not Found") };
            if position() != Some(stored.appended.len()) {
                return text("400 Bad Request", "InvalidFlushPosition");
            }
            stored.appended.extend_from_slice(&request.body);
            Response::empty("202 Accepted")
        }
        ("PATCH", _, Some("flush"), _) => {
            let Some(stored) = lake.files.get_mut(&file) else { return Response::empty("404 Not Found") };
            if position() != Some(stored.appended.len()) {
                return text("400 Bad Request", "InvalidFlushPosition");
            }
            stored.visible = stored.appended.clone();
            lake.keep(&file);
            Response::empty("200 OK")
        }
        ("PUT", _, _, Some("legacy")) => {
            let source =
                request.headers.get("x-ms-rename-source").map(|source| source.trim_start_matches('/').to_owned()).unwrap_or_default();
            let Some(moved) = lake.files.remove(&source) else { return Response::empty("404 Not Found") };
            lake.forget(&source);
            lake.files.insert(file.clone(), moved);
            lake.keep(&file);
            Response::empty("201 Created")
        }
        ("GET", Some("filesystem"), _, _) => {
            let root = format!("{}/{}/", file, query("directory").unwrap_or_default());
            let mut paths = lake
                .files
                .iter()
                .filter(|(name, _)| name.starts_with(&root))
                .map(|(name, stored)| {
                    serde_json::json!({
                        "name": name.strip_prefix(&format!("{file}/")).unwrap_or(name),
                        "contentLength": stored.visible.len().to_string(),
                        "lastModified": MODIFIED,
                    })
                })
                .collect::<Vec<_>>();
            if paths.is_empty() {
                return text("404 Not Found", "PathNotFound");
            }
            // One Name per Page, So the Plugin's Listing Follows Continuations.
            let total = paths.len();
            let start = query("continuation").and_then(|token| token.parse::<usize>().ok()).unwrap_or(0).min(total - 1);
            let mut response = json("200 OK", serde_json::json!({ "paths": paths.drain(start..=start).collect::<Vec<_>>() }));
            if start + 1 < total {
                response.headers.push(("x-ms-continuation", (start + 1).to_string()));
            }
            response
        }
        ("GET", None, _, _) => {
            let Some(stored) = lake.files.get(&file) else { return Response::empty("404 Not Found") };
            let range = request.headers.get("range").and_then(|range| range.strip_prefix("bytes=")).and_then(|range| range.split_once('-'));
            let (start, end) = range
                .and_then(|(start, end)| Some((start.parse::<usize>().ok()?, end.parse::<usize>().ok()?)))
                .unwrap_or((0, usize::MAX - 1));
            if start >= stored.visible.len() {
                return Response::empty("416 Range Not Satisfiable");
            }
            Response {
                status: "206 Partial Content",
                headers: Vec::new(),
                body: stored.visible[start..stored.visible.len().min(end.saturating_add(1))].to_vec(),
            }
        }
        ("DELETE", _, _, _) => match lake.files.remove(&file) {
            Some(_) => {
                lake.forget(&file);
                Response::empty("200 OK")
            }
            None => Response::empty("404 Not Found"),
        },
        _ => Response::empty("400 Bad Request"),
    }
}

fn json(status: &'static str, value: serde_json::Value) -> Response {
    Response {
        status,
        headers: vec![("content-type", "application/json".into())],
        body: value.to_string().into_bytes(),
    }
}

fn text(status: &'static str, body: &str) -> Response {
    Response {
        status,
        headers: Vec::new(),
        body: body.as_bytes().to_vec(),
    }
}

fn page(title: &str, content: &str) -> Response {
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title></head>\
         <body style=\"font-family: system-ui, sans-serif; margin: 4rem;\"><h1>{title}</h1>{content}</body></html>"
    );
    Response {
        status: "200 OK",
        headers: vec![("content-type", "text/html; charset=utf-8".into())],
        body: body.into_bytes(),
    }
}

fn form(text: &str) -> BTreeMap<String, String> {
    text.split('&').filter_map(|pair| pair.split_once('=')).map(|(name, value)| (decode(name), decode(value))).collect()
}

fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                match std::str::from_utf8(&bytes[index + 1..index + 3]).ok().and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                    Some(byte) => {
                        decoded.push(byte);
                        index += 3;
                        continue;
                    }
                    None => decoded.push(b'%'),
                }
            }
            b'+' => decoded.push(b' '),
            byte => decoded.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (byte as char).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

fn escape(value: &str) -> String {
    value.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{decode, encode};

    #[test]
    fn form_values_round_trip() {
        assert_eq!(decode(&encode("http://localhost:1234/a b")), "http://localhost:1234/a b");
        assert_eq!(decode("a+b%2Fc"), "a b/c");
        assert_eq!(decode("100%"), "100%");
    }
}
