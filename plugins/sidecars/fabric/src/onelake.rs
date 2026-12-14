/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// OneLake Folder: the ADLS Gen2 File Calls Behind the Shared Store

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use prost_types::Timestamp;
use reqwest::{Method, RequestBuilder, Response, StatusCode};
use serde::Deserialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc2822;

// Local Imports
use crate::entra::{SignIn, Tokens, encode, unavailable};
use dokime::sync::{SyncFile, SyncPage};
use dokime::{Error, Result};

/* === Constants === */

/// The ADLS Gen2 REST Version Every Call Names.
const VERSION: &str = "2023-11-03";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// One Folder in a Lakehouse, Reached as One Signed-In Account.
pub struct Folder<'a> {
    pub http: &'a reqwest::Client,
    pub tokens: &'a Tokens,
    pub sign_in: &'a SignIn,
    pub location: &'a Location,
}

/// Where the Shared Store Lives: `https://<endpoint>/<workspace>/<directory>`, Such as
/// `https://onelake.dfs.fabric.microsoft.com/Testing/Results.Lakehouse/Files/dokime`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    /// The Scheme and Host.
    origin: String,
    /// The Workspace, Which ADLS Calls the File System.
    workspace: String,
    /// The Folder Within the Workspace, Without Leading or Trailing Slashes.
    directory: String,
}

#[derive(Deserialize)]
struct Listing {
    #[serde(default)]
    paths: Vec<Listed>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listed {
    name: String,
    #[serde(default)]
    is_directory: Option<String>,
    #[serde(default)]
    content_length: Option<String>,
    #[serde(default)]
    last_modified: Option<String>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Location {
    pub fn parse(url: &str) -> Result<Self> {
        let invalid = || {
            Error::Invalid("Configure the Shared Store: Enter the Lakehouse Folder's OneLake URL, Such as https://onelake.dfs.fabric.microsoft.com/<workspace>/<lakehouse>.Lakehouse/Files/dokime".into())
        };
        let (scheme, rest) = url.trim().split_once("://").ok_or_else(invalid)?;
        let mut parts = rest.trim_end_matches('/').splitn(3, '/');
        let (host, workspace, directory) =
            (parts.next().ok_or_else(invalid)?, parts.next().ok_or_else(invalid)?, parts.next().ok_or_else(invalid)?);
        if !matches!(scheme, "https" | "http") || host.is_empty() || workspace.is_empty() || directory.is_empty() {
            return Err(invalid());
        }
        Ok(Self {
            origin: format!("{scheme}://{host}"),
            workspace: workspace.into(),
            directory: directory.trim_matches('/').into(),
        })
    }

    /// The Folder Holding This One, and This Folder's Name in It.
    pub fn parent(&self) -> Result<(Self, String)> {
        let (parent, name) = self.directory.rsplit_once('/').ok_or_else(|| {
            Error::Invalid(format!("Configure Microsoft Fabric: Name a Folder Inside an Item Instead of {}", self.directory))
        })?;
        Ok((Self { directory: parent.into(), ..self.clone() }, name.into()))
    }

    /// The OneLake Endpoint, the Workspace and the Item This Folder Lies In, Each Named or a GUID.
    pub fn item(&self) -> (&str, &str, &str) {
        let item = self.directory.split('/').next().unwrap_or_default();
        (&self.origin, &self.workspace, item)
    }

    fn file(&self, path: &str) -> String {
        format!("{}/{}/{}/{path}", self.origin, self.workspace, self.directory)
    }
}

impl Folder<'_> {
    /// Write Bytes at an Offset; Offset 0 Starts the File Again and `finish` Makes the Whole File Visible.
    pub async fn write(&self, path: &str, offset: u64, data: Vec<u8>, finish: bool) -> Result<()> {
        let url = checked(path).map(|path| self.location.file(path))?;
        if offset == 0 {
            self.send(Method::PUT, &url, &[("resource", "file".into())], |request| request).await?;
        }
        let length = data.len() as u64;
        if length > 0 {
            let position = offset.to_string();
            self.send(Method::PATCH, &url, &[("action", "append".into()), ("position", position)], |request| request.body(data.clone()))
                .await?;
        }
        if finish {
            let position = (offset + length).to_string();
            self.send(Method::PATCH, &url, &[("action", "flush".into()), ("position", position)], |request| request).await?;
        }
        Ok(())
    }

    /// Read Up to `max_bytes` From an Offset; Past the End Reads Nothing.
    pub async fn read(&self, path: &str, offset: u64, max_bytes: u32) -> Result<Vec<u8>> {
        let url = checked(path).map(|path| self.location.file(path))?;
        if max_bytes == 0 {
            return Ok(Vec::new());
        }
        let range = format!("bytes={offset}-{}", offset + u64::from(max_bytes) - 1);
        let response = self.call(Method::GET, &url, &[], |request| request.header("range", range.clone())).await?;
        if response.status() == StatusCode::RANGE_NOT_SATISFIABLE {
            return Ok(Vec::new());
        }
        let response = success(response, "Read From the Shared Store").await?;
        Ok(response.bytes().await.map_err(|source| unavailable(format!("Read From the Shared Store: {source}")))?.to_vec())
    }

    /// Every File Under the Folder Whose Path Starts With `prefix`, a Page at a Time.
    pub async fn list(&self, prefix: &str, page_token: &str) -> Result<SyncPage> {
        let directory = match prefix.rsplit_once('/') {
            Some((parent, _)) => format!("{}/{}", self.location.directory, checked(parent)?),
            None => self.location.directory.clone(),
        };
        let url = format!("{}/{}", self.location.origin, self.location.workspace);
        let mut query = vec![("resource", "filesystem".to_owned()), ("recursive", "true".to_owned()), ("directory", directory)];
        if !page_token.is_empty() {
            query.push(("continuation", page_token.to_owned()));
        }
        let response = self.call(Method::GET, &url, &query, |request| request).await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(SyncPage {
                files: Vec::new(),
                next_page_token: String::new(),
            });
        }
        let response = success(response, "List the Shared Store").await?;
        let next_page_token =
            response.headers().get("x-ms-continuation").and_then(|value| value.to_str().ok()).unwrap_or_default().to_owned();
        let listing = response.json::<Listing>().await.map_err(|source| unavailable(format!("List the Shared Store: {source}")))?;
        let root = format!("{}/", self.location.directory);
        let files = listing
            .paths
            .into_iter()
            .filter(|listed| listed.is_directory.as_deref() != Some("true"))
            .filter_map(|listed| {
                let path = listed.name.strip_prefix(&root)?.to_owned();
                path.starts_with(prefix).then(|| SyncFile {
                    path,
                    length: listed.content_length.and_then(|length| length.parse().ok()).unwrap_or_default(),
                    modified: listed.last_modified.as_deref().and_then(modified),
                })
            })
            .collect();
        Ok(SyncPage { files, next_page_token })
    }

    /// Rename a File, Replacing the Target.
    pub async fn rename(&self, from: &str, to: &str) -> Result<()> {
        let url = checked(to).map(|path| self.location.file(path))?;
        let source = format!("/{}/{}/{}", self.location.workspace, self.location.directory, checked(from)?);
        self.send(Method::PUT, &url, &[("mode", "legacy".into())], |request| request.header("x-ms-rename-source", source.clone())).await
    }

    /// Delete a File; a Missing File Is Already Deleted.
    pub async fn delete(&self, path: &str) -> Result<()> {
        let url = checked(path).map(|path| self.location.file(path))?;
        let response = self.call(Method::DELETE, &url, &[], |request| request).await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(());
        }
        success(response, "Delete From the Shared Store").await.map(|_| ())
    }

    async fn send(
        &self, method: Method, url: &str, query: &[(&str, String)], build: impl Fn(RequestBuilder) -> RequestBuilder,
    ) -> Result<()> {
        let response = self.call(method, url, query, build).await?;
        success(response, "Write to the Shared Store").await.map(|_| ())
    }

    /// Send One Call, Signing In Again Once if OneLake Refuses the Current Token.
    async fn call(
        &self, method: Method, url: &str, query: &[(&str, String)], build: impl Fn(RequestBuilder) -> RequestBuilder,
    ) -> Result<Response> {
        for attempt in 0..2 {
            let token = self.tokens.token(self.http, self.sign_in, crate::entra::ONELAKE).await?;
            let query = query.iter().map(|(name, value)| format!("{name}={}", encode(value))).collect::<Vec<_>>().join("&");
            let url = if query.is_empty() { url.to_owned() } else { format!("{url}?{query}") };
            let request = self.http.request(method.clone(), url).bearer_auth(token).header("x-ms-version", VERSION);
            let response = build(request).send().await.map_err(|source| {
                unavailable(format!("Reach Microsoft Fabric: Check the Network and That the Capacity Is Running: {source}"))
            })?;
            if response.status() == StatusCode::UNAUTHORIZED && attempt == 0 {
                self.tokens.forget().await;
                continue;
            }
            return Ok(response);
        }
        unreachable!("the second attempt always returns")
    }
}

/* === Public Functions === */

/* === Private Functions === */

/// A Store Path the Host Sent, Refused if It Could Leave the Folder.
fn checked(path: &str) -> Result<&str> {
    let escapes = path.split('/').any(|part| part.is_empty() || part == "." || part == "..");
    if path.is_empty() || escapes || path.contains(['\\', '?', '#', '%']) {
        return Err(Error::Invalid(format!("Use the Shared Store: Select a Relative Path Instead of {path}")));
    }
    Ok(path)
}

async fn success(response: Response, action: &str) -> Result<Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let detail = response.text().await.unwrap_or_default();
    let detail = detail.lines().next().unwrap_or_default().chars().take(300).collect::<String>();
    let message = format!("{action}: Microsoft Fabric Answered {status} {detail}");
    Err(match status {
        StatusCode::FORBIDDEN => Error::Invalid(format!("{message}; Ask for Contributor Access to the Fabric Workspace")),
        StatusCode::UNAUTHORIZED => Error::Invalid(format!("{message}; Sign In to Microsoft Fabric Again")),
        status if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS => unavailable(message),
        _ => Error::Invalid(message),
    })
}

fn modified(value: &str) -> Option<Timestamp> {
    let at = OffsetDateTime::parse(value, &Rfc2822).ok()?;
    Some(Timestamp {
        seconds: at.unix_timestamp(),
        nanos: at.nanosecond() as i32,
    })
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{Location, checked, modified};

    #[test]
    fn the_store_url_names_the_workspace_and_folder() {
        let location = Location::parse("https://onelake.dfs.fabric.microsoft.com/Testing/Results.Lakehouse/Files/dokime/").unwrap();
        assert_eq!(location.file("a/b.zip"), "https://onelake.dfs.fabric.microsoft.com/Testing/Results.Lakehouse/Files/dokime/a/b.zip");
        assert!(Location::parse("https://onelake.dfs.fabric.microsoft.com/Testing").is_err());
        assert!(Location::parse("onelake/Testing/Results").is_err());
        let zone = Location::parse("https://onelake.dfs.fabric.microsoft.com/Testing/Results.MountedRelationalDatabase/Files/LandingZone")
            .unwrap();
        let (files, name) = zone.parent().unwrap();
        assert_eq!(
            (files.file("x"), name.as_str()),
            ("https://onelake.dfs.fabric.microsoft.com/Testing/Results.MountedRelationalDatabase/Files/x".into(), "LandingZone")
        );
        assert!(Location::parse("https://onelake.dfs.fabric.microsoft.com/Testing/Results").unwrap().parent().is_err());
    }

    #[test]
    fn paths_stay_inside_the_folder() {
        assert!(checked("host/executions/a.zip").is_ok());
        for path in ["", "/a", "a/../b", "a//b", "a/./b", "a?b", "a\\b"] {
            assert!(checked(path).is_err(), "{path}");
        }
    }

    #[test]
    fn listed_times_are_read() {
        assert_eq!(modified("Sun, 13 Dec 2026 06:00:00 GMT").map(|at| at.seconds), Some(1_797_141_600));
    }
}
