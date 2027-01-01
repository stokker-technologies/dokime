/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Resolve And Cache Integrity-Checked Release Artifacts.

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::env;
use std::fs;
use std::io;
use std::io::Write;
use std::{
    collections::BTreeMap,
    error::Error as _,
    path::{Path, PathBuf},
    time::Duration,
};

// Third Party Imports
use reqwest::{
    StatusCode,
    header::{AUTHORIZATION, HeaderMap, HeaderValue},
};
use semver::Version;
use serde::Deserialize;

// Local Imports
use super::{Error, Observer, Transfer, distribution};

/* === Constants === */

const METADATA_MAX_BYTES: usize = 1024 * 1024;

// Bounds Silence, Not Duration: Every Received Chunk Restarts It, So Slow Downloads Finish.
pub(super) const STALL_TIMEOUT: Duration = Duration::from_secs(30);

// The Mutable Prerelease Channel Whose Distribution Metadata Supplies Its Dokime Version.
pub const NIGHTLY: &str = "nightly";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub struct Release {
    client: reqwest::Client,
    assets: BTreeMap<String, reqwest::Url>,
    sums: BTreeMap<String, String>,
    cache: PathBuf,
}

#[derive(Deserialize)]
struct Metadata {
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: reqwest::Url,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Release {
    pub async fn resolve(version: &str, observer: &mut Observer<'_>) -> Result<Self, Error> {
        if version != NIGHTLY {
            Version::parse(version).map_err(|error| Error::Invalid(error.to_string()))?;
        }
        let tag = if version == NIGHTLY { version.to_owned() } else { format!("v{version}") };
        let client = client(STALL_TIMEOUT)?;
        let repository = env!("CARGO_PKG_REPOSITORY")
            .strip_prefix("https://github.com/")
            .ok_or_else(|| Error::Invalid("Rebuild the CLI With Its GitHub Repository URL".into()))?;
        let url = reqwest::Url::parse(&format!("https://api.github.com/repos/{repository}/releases/tags/{tag}"))
            .map_err(|error| Error::Invalid(error.to_string()))?;
        let bytes = fetch(&client, &url, METADATA_MAX_BYTES, "release details", observer).await?;
        let metadata: Metadata = serde_json::from_slice(&bytes)?;
        let mut assets = BTreeMap::new();
        for asset in metadata.assets {
            let url = &asset.browser_download_url;
            let safe_url = url.scheme() == "https" && url.username().is_empty() && url.password().is_none();
            if !safe_url || url.fragment().is_some() || !distribution::filename(&asset.name) {
                return Err(Error::Invalid("invalid release asset location".into()));
            }
            if assets.insert(asset.name, asset.browser_download_url).is_some() {
                return Err(Error::Invalid("duplicate release asset name".into()));
            }
        }
        Self::open(client, assets, cache_root()?, observer).await
    }

    async fn open(
        client: reqwest::Client, assets: BTreeMap<String, reqwest::Url>, cache: PathBuf, observer: &mut Observer<'_>,
    ) -> Result<Self, Error> {
        let sums_url = assets.get("SHA256SUMS").ok_or_else(|| Error::Invalid("release has no SHA256SUMS".into()))?;
        let bytes = fetch(&client, sums_url, METADATA_MAX_BYTES, "checksums", observer).await?;
        let sums = distribution::checksums(&bytes)?;
        fs::create_dir_all(&cache)?;
        Ok(Self { client, assets, sums, cache })
    }

    pub async fn distribution(
        &self, version: &str, target: &str, destination: &Path, observer: &mut Observer<'_>,
    ) -> Result<(String, usize), Error> {
        let name = self.distribution_name(version, target)?;
        let suffix = format!("-{target}.zip");
        let version = name
            .strip_prefix("dokime-distribution-")
            .and_then(|name| name.strip_suffix(&suffix))
            .ok_or_else(|| Error::Invalid("invalid distribution archive name".into()))?;
        Version::parse(version).map_err(|error| Error::Invalid(error.to_string()))?;
        let bytes = self.download(&name, distribution::ARCHIVE_MAX_BYTES, &format!("Dokime {version}"), observer).await?;
        observer.activity("unpacking", None);
        super::distribution::extract(&bytes, destination, distribution::EXPANDED_MAX_BYTES)?;
        Ok((version.to_owned(), bytes.len()))
    }

    pub async fn plugins(
        &self, names: &[String], target: &str, version: &str, destination: &Path, observer: &mut Observer<'_>,
    ) -> Result<Vec<PathBuf>, Error> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let suffix = if target.contains("windows") { "zip" } else { "tar.gz" };
        let name = format!("dokime-plugins-{version}-{target}.{suffix}");
        let bytes = self.download(&name, distribution::ARCHIVE_MAX_BYTES, "plugins", observer).await?;
        let paths = super::plugins::unpack(&bytes, &name, destination)?;
        super::plugins::select(&paths, names)
    }

    fn distribution_name(&self, version: &str, target: &str) -> Result<String, Error> {
        if version != NIGHTLY {
            return Ok(format!("dokime-distribution-{version}-{target}.zip"));
        }
        let suffix = format!("-{target}.zip");
        let mut candidates = self.assets.keys().filter(|name| name.starts_with("dokime-distribution-") && name.ends_with(&suffix));
        let name = candidates.next().ok_or_else(|| Error::Invalid("release has no native distribution archive".into()))?;
        if candidates.next().is_some() {
            return Err(Error::Invalid("release has multiple native distribution archives".into()));
        }
        let version = name.trim_start_matches("dokime-distribution-").trim_end_matches(&suffix);
        Version::parse(version).map_err(|error| Error::Invalid(error.to_string()))?;
        Ok(name.clone())
    }

    async fn download(&self, name: &str, maximum: usize, label: &str, observer: &mut Observer<'_>) -> Result<Vec<u8>, Error> {
        let expected = self.sums.get(name).ok_or_else(|| Error::Invalid(format!("SHA256SUMS has no {name} entry")))?;
        let cached = self.cache.join(expected.to_ascii_lowercase());
        match fs::symlink_metadata(&cached) {
            Ok(metadata) => {
                if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > maximum as u64 {
                    return Err(Error::Invalid("invalid release cache entry".into()));
                }
                let bytes = fs::read(&cached)?;
                if distribution::verify(&bytes, expected).is_ok() {
                    return Ok(bytes);
                }
                fs::remove_file(&cached)?;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }

        let url = self.assets.get(name).ok_or_else(|| Error::Invalid(format!("release has no {name} asset")))?;
        let bytes = fetch(&self.client, url, maximum, label, observer).await?;
        distribution::verify(&bytes, expected)?;
        let mut staged = tempfile::NamedTempFile::new_in(&self.cache)?;
        Write::write_all(&mut staged, &bytes)?;
        match staged.persist_noclobber(&cached) {
            Ok(_) => {}
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                let metadata = fs::symlink_metadata(&cached)?;
                if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > maximum as u64 {
                    return Err(Error::Invalid("invalid concurrent release cache entry".into()));
                }
                distribution::verify(&fs::read(&cached)?, expected)?;
            }
            Err(error) => return Err(error.error.into()),
        }
        Ok(bytes)
    }
}

/* === Public Functions === */

/* === Private Functions === */

pub(super) fn client(stall: Duration) -> Result<reqwest::Client, Error> {
    builder(stall).https_only(true).build().map_err(|error| Error::Invalid(error.to_string()))
}

fn builder(stall: Duration) -> reqwest::ClientBuilder {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    reqwest::Client::builder().user_agent("dokime").connect_timeout(stall).read_timeout(stall)
}

pub(super) async fn fetch(
    client: &reqwest::Client, url: &reqwest::Url, maximum: usize, label: &str, observer: &mut Observer<'_>,
) -> Result<Vec<u8>, Error> {
    let activity = format!("downloading {label}");
    observer.activity(&activity, None);
    let request = request(client, url, |name| env::var(name).ok())?;
    let response = request.send().await.map_err(|error| interrupted(label, None, error))?;
    if response.url().host_str() == Some("api.github.com") {
        rate_limit(response.status(), response.headers())?;
    }
    let mut response = response.error_for_status().map_err(|error| interrupted(label, None, error))?;
    if response.content_length().is_some_and(|length| length > maximum as u64) {
        return Err(Error::Invalid("release response exceeds its byte limit".into()));
    }
    let mut transfer = Transfer {
        received: 0,
        total: response.content_length(),
    };
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| interrupted(label, Some(transfer), error))? {
        if chunk.len() > maximum.saturating_sub(bytes.len()) {
            return Err(Error::Invalid("release response exceeds its byte limit".into()));
        }
        bytes.extend_from_slice(&chunk);
        transfer.received = bytes.len() as u64;
        observer.activity(&activity, Some(transfer));
    }
    Ok(bytes)
}

fn interrupted(name: &str, transfer: Option<Transfer>, error: reqwest::Error) -> Error {
    // Redirected Asset URLs Carry Signed Queries.
    let error = error.without_url();
    let mut reason = if error.is_timeout() {
        "the server stopped responding".to_owned()
    } else {
        let mut cause = error.source();
        let mut root = error.to_string();
        while let Some(error) = cause {
            root = error.to_string();
            cause = error.source();
        }
        root
    };
    if let Some(transfer) = transfer {
        reason = format!("{reason} after {transfer}");
    }
    Error::Download { name: name.to_owned(), reason }
}

fn request(
    client: &reqwest::Client, url: &reqwest::Url, mut variable: impl FnMut(&str) -> Option<String>,
) -> Result<reqwest::RequestBuilder, Error> {
    let request = client.get(url.clone());
    if url.scheme() != "https" || url.host_str() != Some("api.github.com") {
        return Ok(request);
    }
    let token =
        variable("GITHUB_TOKEN").filter(|token| !token.is_empty()).or_else(|| variable("GH_TOKEN").filter(|token| !token.is_empty()));
    let Some(token) = token else {
        return Ok(request);
    };
    let mut authorization =
        HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| Error::Invalid("invalid GitHub token header value".into()))?;
    authorization.set_sensitive(true);
    // Reqwest Strips Authorization On Cross-Host Redirects; Never Use Client Default Headers.
    Ok(request.header(AUTHORIZATION, authorization))
}

fn rate_limit(status: StatusCode, headers: &HeaderMap) -> Result<(), Error> {
    let exhausted = headers.get("x-ratelimit-remaining").is_some_and(|value| value == "0");
    let limited =
        status == StatusCode::TOO_MANY_REQUESTS || (status == StatusCode::FORBIDDEN && (exhausted || headers.contains_key("retry-after")));
    if !limited {
        return Ok(());
    }
    let number = |name: &str| headers.get(name).and_then(|value| value.to_str().ok()).and_then(|value| value.parse::<u64>().ok());
    Err(Error::GithubRateLimit {
        limit: number("x-ratelimit-limit"),
        reset: number("x-ratelimit-reset"),
    })
}

fn cache_root() -> Result<PathBuf, Error> {
    let root = if cfg!(target_os = "windows") {
        env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
    };
    let root = root.filter(|path| path.is_absolute()).ok_or_else(|| Error::Invalid("Set an Absolute Per-User Cache Directory".into()))?;
    Ok(root.join("dokime/releases/sha256"))
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::super::{Event, Stage};
    use super::*;
    use std::future;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
        time,
    };

    fn client() -> reqwest::Client {
        super::builder(Duration::from_secs(1)).no_proxy().build().unwrap()
    }

    // Serves Four of `length` Promised Bytes, Each After a Pause, Then Holds the Connection Open.
    async fn trickle(length: usize) -> (Result<Vec<u8>, Error>, Vec<Option<Transfer>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = reqwest::Url::parse(&format!("http://{}/kit.zip", listener.local_addr().unwrap())).unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = stream.read(&mut [0; 4096]).await.unwrap();
            stream.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {length}\r\n\r\n").as_bytes()).await.unwrap();
            for _ in 0..4 {
                time::sleep(Duration::from_millis(400)).await;
                stream.write_all(b"x").await.unwrap();
            }
            future::pending::<()>().await;
        });
        let mut transfers = Vec::new();
        let mut report = |event: Event| {
            if let Event::Active(activity) = event {
                transfers.push(activity.transfer);
            }
        };
        let mut observer = Observer::new(&mut report);
        observer.begin(Stage::Kit);
        let result = fetch(&client(), &url, 64, "Dokime 1.2.3", &mut observer).await;
        server.abort();
        (result, transfers)
    }

    #[tokio::test]
    async fn slow_downloads_outlast_the_stall_timeout_and_report_progress() {
        let (result, transfers) = trickle(4).await;
        assert_eq!(result.unwrap(), b"xxxx");
        let expected = (1..=4).map(|received| Some(Transfer { received, total: Some(4) }));
        assert_eq!(transfers, [None].into_iter().chain(expected).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn stalled_downloads_fail() {
        let (result, _) = trickle(8).await;
        let error = result.unwrap_err().to_string();
        assert!(error.starts_with("Download Dokime 1.2.3: the server stopped responding after"), "{error}");
    }

    #[test]
    fn nightly_selects_exactly_one_native_kit() {
        let mut release = Release {
            client: client(),
            assets: BTreeMap::new(),
            sums: BTreeMap::new(),
            cache: PathBuf::new(),
        };
        assert!(release.distribution_name(NIGHTLY, "x86_64-pc-windows-msvc").is_err());
        release.assets.insert(
            "dokime-distribution-1.2.3-x86_64-pc-windows-msvc.zip".into(),
            reqwest::Url::parse("https://example.test/kit.zip").unwrap(),
        );
        assert_eq!(
            release.distribution_name(NIGHTLY, "x86_64-pc-windows-msvc").unwrap(),
            "dokime-distribution-1.2.3-x86_64-pc-windows-msvc.zip"
        );
        release.assets.insert(
            "dokime-distribution-1.2.4-x86_64-pc-windows-msvc.zip".into(),
            reqwest::Url::parse("https://example.test/kit-2.zip").unwrap(),
        );
        assert!(release.distribution_name(NIGHTLY, "x86_64-pc-windows-msvc").is_err());
    }

    #[test]
    fn github_authentication() {
        let client = client();
        let url = reqwest::Url::parse("https://api.github.com/repos/example/project/releases/latest").unwrap();
        for (github, gh, expected) in [
            (Some("primary"), Some("fallback"), Some("Bearer primary")),
            (None, Some("fallback"), Some("Bearer fallback")),
            (Some(""), Some("fallback"), Some("Bearer fallback")),
            (None, None, None),
            (Some(""), Some(""), None),
        ] {
            let request =
                request(&client, &url, |name| if name == "GITHUB_TOKEN" { github.map(str::to_owned) } else { gh.map(str::to_owned) })
                    .unwrap()
                    .build()
                    .unwrap();
            let authorization = request.headers().get(AUTHORIZATION);
            assert_eq!(authorization.map(|value| value.to_str().unwrap()), expected);
            if let Some(authorization) = authorization {
                assert!(authorization.is_sensitive());
                assert!(!format!("{request:?}").contains(github.filter(|value| !value.is_empty()).or(gh).unwrap()));
            }
        }
    }

    #[test]
    fn host_isolation() {
        let client = client();
        for location in [
            "https://objects.githubusercontent.com/asset",
            "https://github.com/example/project/releases/download/v1/asset",
            "https://api.github.com.example.com/asset",
            "https://example.com/asset",
            "http://api.github.com/asset",
        ] {
            let url = reqwest::Url::parse(location).unwrap();
            let request = request(&client, &url, |_| Some("private-token".into())).unwrap().build().unwrap();
            assert!(!request.headers().contains_key(AUTHORIZATION));
        }
    }

    #[test]
    fn token_redaction() {
        let client = client();
        let url = reqwest::Url::parse("https://api.github.com/").unwrap();
        let token = "private-token\r\ninjected: value";
        let error = request(&client, &url, |_| Some(token.into())).unwrap_err();
        assert!(!error.to_string().contains("private-token"));
        assert!(!format!("{error:?}").contains("private-token"));
    }

    #[test]
    fn rate_limit_errors() {
        let mut headers = HeaderMap::new();
        headers.insert("x-ratelimit-remaining", HeaderValue::from_static("0"));
        headers.insert("x-ratelimit-limit", HeaderValue::from_static("60"));
        headers.insert("x-ratelimit-reset", HeaderValue::from_static("1793534400"));
        for status in [StatusCode::FORBIDDEN, StatusCode::TOO_MANY_REQUESTS] {
            let error = rate_limit(status, &headers).unwrap_err();
            assert!(matches!(error, Error::GithubRateLimit { limit: Some(60), reset: Some(1793534400) }));
        }
        assert!(rate_limit(StatusCode::OK, &headers).is_ok());
        assert!(rate_limit(StatusCode::NOT_FOUND, &headers).is_ok());
        let mut headers = HeaderMap::new();
        assert!(rate_limit(StatusCode::FORBIDDEN, &headers).is_ok());
        let error = rate_limit(StatusCode::TOO_MANY_REQUESTS, &headers).unwrap_err();
        assert!(matches!(error, Error::GithubRateLimit { limit: None, reset: None }));
        headers.insert("retry-after", HeaderValue::from_static("30"));
        headers.insert("x-ratelimit-reset", HeaderValue::from_static("invalid"));
        assert!(matches!(rate_limit(StatusCode::FORBIDDEN, &headers), Err(Error::GithubRateLimit { reset: None, .. })));
    }
}
