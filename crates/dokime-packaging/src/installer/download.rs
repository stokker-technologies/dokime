/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Download Files Over Connections That Stall or Drop.

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    env,
    error::Error as _,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, Write},
    mem,
    path::{Path, PathBuf},
    time::Duration,
};

// Third Party Imports
use reqwest::{
    StatusCode,
    header::{AUTHORIZATION, CONTENT_RANGE, HeaderMap, HeaderValue, RANGE},
};
use tokio::time;

// Local Imports
use super::{Error, Observer, Transfer, distribution};

/* === Constants === */

// Bounds Silence, Not Duration: Every Received Chunk Restarts It, So Slow Downloads Finish.
const STALL_TIMEOUT: Duration = Duration::from_secs(30);

// Consecutive Failures Without PROGRESS_BYTES in Between, Each Followed by Twice the Previous Pause.
const ATTEMPTS: u32 = 5;
const FIRST_PAUSE: Duration = Duration::from_secs(1);
const PROGRESS_BYTES: usize = 1024 * 1024;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub(super) struct Downloader {
    client: reqwest::Client,
    pause: Duration,
}

pub(super) struct Source<'a> {
    pub url: &'a reqwest::Url,
    pub label: &'a str,
    pub maximum: usize,
    pub sha256: Option<&'a str>,
}

/// Received Bytes, Mirrored to a File When a Later Run Should Continue From Them.
#[derive(Default)]
pub(super) struct Partial {
    bytes: Vec<u8>,
    file: Option<(File, PathBuf)>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Partial {
    pub fn open(path: &Path) -> Result<Self, Error> {
        let mut file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path)?;
        // Another Run Downloading the Same File Keeps It; This One Stays in Memory.
        if file.try_lock().is_err() {
            return Ok(Self::default());
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(Self {
            bytes,
            file: Some((file, path.to_owned())),
        })
    }

    /// Move the Finished File to Its Final Path and Return Its Bytes.
    pub fn publish(self, destination: &Path) -> Result<Vec<u8>, Error> {
        if let Some((file, path)) = self.file {
            fs::rename(path, destination)?;
            drop(file);
        }
        Ok(self.bytes)
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    fn append(&mut self, chunk: &[u8]) -> Result<(), Error> {
        if let Some((file, _)) = &mut self.file {
            file.write_all(chunk)?;
        }
        self.bytes.extend_from_slice(chunk);
        Ok(())
    }

    fn clear(&mut self) -> Result<(), Error> {
        if let Some((file, _)) = &mut self.file {
            file.set_len(0)?;
            file.rewind()?;
        }
        self.bytes.clear();
        Ok(())
    }
}

impl Source<'_> {
    fn verified(&self, bytes: &[u8]) -> bool {
        self.sha256.is_none_or(|expected| distribution::verify(bytes, expected).is_ok())
    }

    fn failure(&self, reason: impl Into<String>) -> Error {
        Error::Download {
            name: self.label.to_owned(),
            reason: reason.into(),
        }
    }

    fn interrupted(&self, transfer: Option<Transfer>, error: reqwest::Error) -> Error {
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
        self.failure(reason)
    }
}

impl Downloader {
    pub fn new() -> Result<Self, Error> {
        let client = builder(STALL_TIMEOUT).https_only(true).build().map_err(|error| Error::Invalid(error.to_string()))?;
        Ok(Self { client, pause: FIRST_PAUSE })
    }

    /// Fill `partial` With the Complete, Verified File.
    pub async fn fetch(&self, source: &Source<'_>, partial: &mut Partial, observer: &mut Observer<'_>) -> Result<(), Error> {
        let mut inherited = !partial.bytes.is_empty();
        if inherited && source.sha256.is_some() && source.verified(&partial.bytes) {
            return Ok(());
        }
        let mut furthest = partial.bytes.len();
        let mut failures = 0;
        loop {
            match self.attempt(source, partial, observer).await {
                Ok(()) if source.verified(&partial.bytes) => return Ok(()),
                Ok(()) => {
                    partial.clear()?;
                    // Blame the Bytes an Earlier Run Left Behind Before Blaming the Server.
                    if !mem::take(&mut inherited) {
                        return Err(source.failure("the received file does not match its checksum"));
                    }
                    furthest = 0;
                }
                Err(error @ Error::Download { .. }) => {
                    if partial.bytes.len() >= furthest + PROGRESS_BYTES {
                        furthest = partial.bytes.len();
                        failures = 0;
                    }
                    failures += 1;
                    if failures == ATTEMPTS {
                        return Err(error);
                    }
                    let pause = self.pause * 2u32.pow(failures - 1);
                    observer.activity(&format!("connection lost, trying again in {} s", pause.as_secs()), None);
                    time::sleep(pause).await;
                }
                Err(error) => return Err(error),
            }
        }
    }

    // Download Errors Are Worth Another Attempt; All Others Are Final.
    async fn attempt(&self, source: &Source<'_>, partial: &mut Partial, observer: &mut Observer<'_>) -> Result<(), Error> {
        let activity = format!("downloading {}", source.label);
        observer.activity(&activity, None);
        let mut request = request(&self.client, source.url, |name| env::var(name).ok())?;
        let offset = partial.bytes.len();
        if offset > 0 {
            request = request.header(RANGE, format!("bytes={offset}-"));
        }
        let response = request.send().await.map_err(|error| source.interrupted(None, error))?;
        if response.url().host_str() == Some("api.github.com") {
            rate_limit(response.status(), response.headers())?;
        }
        match response.status() {
            StatusCode::NOT_FOUND => return Err(Error::NotFound { name: source.label.to_owned() }),
            // Nothing Follows the Received Bytes; The Checksum Decides Whether They Are Complete.
            StatusCode::RANGE_NOT_SATISFIABLE if offset > 0 => return Ok(()),
            _ => {}
        }
        let mut response = response.error_for_status().map_err(|error| source.interrupted(None, error))?;
        let continued = response.status() == StatusCode::PARTIAL_CONTENT
            && response
                .headers()
                .get(CONTENT_RANGE)
                .and_then(|range| range.to_str().ok())
                .is_some_and(|range| range.starts_with(&format!("bytes {offset}-")));
        if !continued {
            partial.clear()?;
            if response.status() == StatusCode::PARTIAL_CONTENT {
                return Err(source.failure("the server continued at the wrong position"));
            }
        }
        let total = response.content_length().map(|length| length + partial.bytes.len() as u64);
        if total.is_some_and(|total| total > source.maximum as u64) {
            return Err(Error::Invalid("release response exceeds its byte limit".into()));
        }
        let mut transfer = Transfer {
            received: partial.bytes.len() as u64,
            total,
        };
        while let Some(chunk) = response.chunk().await.map_err(|error| source.interrupted(Some(transfer), error))? {
            if chunk.len() > source.maximum.saturating_sub(partial.bytes.len()) {
                return Err(Error::Invalid("release response exceeds its byte limit".into()));
            }
            partial.append(&chunk)?;
            transfer.received = partial.bytes.len() as u64;
            observer.activity(&activity, Some(transfer));
        }
        Ok(())
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn builder(stall: Duration) -> reqwest::ClientBuilder {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    reqwest::Client::builder().user_agent("dokime").connect_timeout(stall).read_timeout(stall)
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

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::super::{Event, Stage};
    use super::*;
    use std::{future, ops::Range};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
        task::JoinHandle,
    };

    const CONTENT: &[u8] = b"abcdefgh";

    // How the Test Server Ends One Response.
    #[derive(Clone, Copy)]
    enum Reply {
        Whole,
        /// Each Byte After a Pause.
        Slow,
        DropAfter(usize),
        StallAfter(usize),
        /// The Whole File, Whatever Range Was Asked For.
        WithoutRanges,
    }

    fn client() -> reqwest::Client {
        builder(Duration::from_secs(1)).no_proxy().build().unwrap()
    }

    fn downloader() -> Downloader {
        Downloader {
            client: client(),
            pause: Duration::from_millis(1),
        }
    }

    // Answers One Connection per Reply, Then Refuses; Returns the Requested Offsets.
    async fn serve(replies: Vec<Reply>) -> (reqwest::Url, JoinHandle<Vec<usize>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = reqwest::Url::parse(&format!("http://{}/kit.zip", listener.local_addr().unwrap())).unwrap();
        let server = tokio::spawn(async move {
            let mut offsets = Vec::new();
            for reply in replies {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = [0; 4096];
                let length = stream.read(&mut request).await.unwrap();
                let request = String::from_utf8_lossy(&request[..length]).to_lowercase();
                let offset = request.split("range: bytes=").nth(1).map_or(0, |rest| rest.split('-').next().unwrap().parse().unwrap());
                offsets.push(offset);
                let start = if matches!(reply, Reply::WithoutRanges) { 0 } else { offset };
                let body = CONTENT.get(start..).unwrap_or_default();
                let head = if body.is_empty() {
                    "416 Range Not Satisfiable\r\n".to_owned()
                } else if start > 0 {
                    format!("206 Partial Content\r\ncontent-range: bytes {start}-{}/{}\r\n", CONTENT.len() - 1, CONTENT.len())
                } else {
                    "200 OK\r\n".to_owned()
                };
                let head = format!("HTTP/1.1 {head}connection: close\r\ncontent-length: {}\r\n\r\n", body.len());
                stream.write_all(head.as_bytes()).await.unwrap();
                let sent = |range: Range<usize>| &body[range.start..range.end.min(body.len())];
                match reply {
                    Reply::Whole | Reply::WithoutRanges => stream.write_all(body).await.unwrap(),
                    Reply::Slow => {
                        for byte in body {
                            time::sleep(Duration::from_millis(200)).await;
                            stream.write_all(&[*byte]).await.unwrap();
                        }
                    }
                    Reply::DropAfter(count) => stream.write_all(sent(0..count)).await.unwrap(),
                    Reply::StallAfter(count) => {
                        stream.write_all(sent(0..count)).await.unwrap();
                        tokio::spawn(async move {
                            let _stream = stream;
                            future::pending::<()>().await;
                        });
                    }
                }
            }
            offsets
        });
        (url, server)
    }

    async fn fetch(url: &reqwest::Url, partial: &mut Partial) -> (Result<(), Error>, Vec<Option<Transfer>>) {
        let sha256 = distribution::digest(CONTENT);
        let source = Source {
            url,
            label: "Dokime 1.2.3",
            maximum: 64,
            sha256: Some(&sha256),
        };
        let mut transfers = Vec::new();
        let mut report = |event: Event| {
            if let Event::Active(activity) = event {
                transfers.push(activity.transfer);
            }
        };
        let mut observer = Observer::new(&mut report);
        observer.begin(Stage::Kit);
        let result = downloader().fetch(&source, partial, &mut observer).await;
        (result, transfers)
    }

    #[tokio::test]
    async fn slow_downloads_outlast_the_stall_timeout_and_report_progress() {
        let (url, server) = serve(vec![Reply::Slow]).await;
        let mut partial = Partial::default();
        let (result, transfers) = fetch(&url, &mut partial).await;
        result.unwrap();
        assert_eq!(partial.into_bytes(), CONTENT);
        let expected = (1..=8).map(|received| Some(Transfer { received, total: Some(8) }));
        assert_eq!(transfers, [None].into_iter().chain(expected).collect::<Vec<_>>());
        assert_eq!(server.await.unwrap(), [0]);
    }

    #[tokio::test]
    async fn dropped_and_stalled_downloads_continue_where_they_stopped() {
        let (url, server) = serve(vec![Reply::DropAfter(3), Reply::StallAfter(2), Reply::Whole]).await;
        let mut partial = Partial::default();
        let (result, transfers) = fetch(&url, &mut partial).await;
        result.unwrap();
        assert_eq!(partial.into_bytes(), CONTENT);
        assert_eq!(server.await.unwrap(), [0, 3, 5]);
        assert_eq!(transfers.last(), Some(&Some(Transfer { received: 8, total: Some(8) })));
    }

    #[tokio::test]
    async fn servers_without_ranges_start_over() {
        let (url, server) = serve(vec![Reply::DropAfter(3), Reply::WithoutRanges]).await;
        let mut partial = Partial::default();
        fetch(&url, &mut partial).await.0.unwrap();
        assert_eq!(partial.into_bytes(), CONTENT);
        assert_eq!(server.await.unwrap(), [0, 3]);
    }

    #[tokio::test]
    async fn later_runs_continue_after_giving_up() {
        let folder = tempfile::tempdir().unwrap();
        let (path, cached) = (folder.path().join("kit.part"), folder.path().join("kit"));
        let mut partial = Partial::open(&path).unwrap();
        partial.append(&CONTENT[..5]).unwrap();
        assert!(Partial::open(&path).unwrap().file.is_none());
        drop(partial);
        let (url, server) = serve(vec![Reply::DropAfter(0); ATTEMPTS as usize]).await;
        let mut partial = Partial::open(&path).unwrap();
        let error = fetch(&url, &mut partial).await.0.unwrap_err().to_string();
        assert!(error.starts_with("Download Dokime 1.2.3: ") && error.contains("Check the Connection"), "{error}");
        assert_eq!(server.await.unwrap(), [5; ATTEMPTS as usize]);
        drop(partial);

        let (url, server) = serve(vec![Reply::Whole]).await;
        let mut partial = Partial::open(&path).unwrap();
        fetch(&url, &mut partial).await.0.unwrap();
        assert_eq!(server.await.unwrap(), [5]);
        assert_eq!(partial.publish(&cached).unwrap(), CONTENT);
        assert_eq!(fs::read(&cached).unwrap(), CONTENT);
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn damaged_leftovers_are_downloaded_again() {
        let folder = tempfile::tempdir().unwrap();
        for leftover in [&b"xxx"[..], b"longer than the file"] {
            let path = folder.path().join("kit.part");
            fs::write(&path, leftover).unwrap();
            let (url, server) = serve(vec![Reply::Whole, Reply::Whole]).await;
            let mut partial = Partial::open(&path).unwrap();
            fetch(&url, &mut partial).await.0.unwrap();
            assert_eq!(server.await.unwrap(), [leftover.len(), 0]);
            assert_eq!(partial.publish(&folder.path().join("kit")).unwrap(), CONTENT);
            assert_eq!(fs::read(folder.path().join("kit")).unwrap(), CONTENT);
        }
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
