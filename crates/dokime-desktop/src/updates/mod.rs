// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

// Self-update. A `Source` names the feed to ask and the key updates must be signed with; `check`
// reads the feed, `download` streams the update to disk while checking its signature, and
// `Install::stage` unpacks it beside the install while the app runs; `Install::finish` puts it in
// place when the app restarts or quits. Every call blocks, so the app runs them off the UI thread.

pub mod helper;
mod policy;
mod sources;
pub(crate) use policy::Preferences;
pub mod error;
pub mod feed;
pub mod install;
pub mod stage;
pub mod verify;

pub use error::{Error, Result};
pub use feed::{Asset, Feed};
pub use install::Install;
pub use semver::Version;
pub use stage::Staged;
pub use verify::Key;

use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The feed's file name in a release.
pub const FEED_FILE: &str = "latest.json";

/// The largest feed read.
const FEED_LIMIT: u64 = 1 << 20;

/// The largest update downloaded.
const DOWNLOAD_LIMIT: u64 = 1 << 30;

/// How long connecting and each read may take.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Where updates come from: the feed's address (`https://`, `http://` or `file://`) and the key
/// that must have signed them. Without a key, releases are offered as a download page only.
#[derive(Clone, Debug)]
pub struct Source {
    pub feed: String,
    pub key: Option<Key>,
    /// Sent as the User-Agent, such as `Dokime/0.1.0`.
    pub agent: String,
}

/// A newer release than the running one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub notes: String,
    pub page: Option<String>,
    /// The signed file this install can update itself with, if any.
    pub asset: Option<Asset>,
}

impl Source {
    /// The release to offer an app at `current` installed as `install`, if the feed has a newer one.
    pub fn check(&self, current: &Version, install: &Install) -> Result<Option<Release>> {
        let mut text = String::new();
        self.open(&self.feed)?.0.take(FEED_LIMIT).read_to_string(&mut text)?;
        let keys = if install.applies_itself() { install.platform_keys() } else { Vec::new() };
        Feed::parse(&text)?.offer(current, &keys, self.key.is_some())
    }

    /// Downloads `release`'s asset into `folder`, reporting bytes done and the total when known, and
    /// returns the file once its signature holds. A file that fails the check is deleted.
    pub fn download(&self, release: &Release, folder: &Path, mut progress: impl FnMut(u64, Option<u64>)) -> Result<PathBuf> {
        let asset = release.asset.as_ref().ok_or(Error::Unsupported("this release has no update for this install"))?;
        let key = self.key.as_ref().ok_or(Error::Unsupported("this build has no update key"))?;
        let name = file_name(&asset.url)?;
        let signature = verify::signature(&asset.signature)?;
        // The Signature Names the File It Was Made For, and That Name Carries the Version, So an Old
        // Signed Installer Cannot Pass for a New Release.
        let signed = verify::signed_file(&signature).unwrap_or_default();
        if signed != name || !name.starts_with(&format!("dokime-{}-", release.version)) {
            return Err(Error::Signature(format!("it was made for {signed:?}, not {name:?} of version {}", release.version)));
        }
        let mut verifier = key.verifier(&signature)?;

        std::fs::create_dir_all(folder)?;
        let path = folder.join(&name);
        let partial = folder.join(format!("{name}.part"));
        let (mut reader, length) = self.open(&asset.url)?;
        let total = length.or(asset.size);
        if total.is_some_and(|total| total > DOWNLOAD_LIMIT) {
            return Err(Error::TooLarge(DOWNLOAD_LIMIT));
        }
        let result = (|| {
            let mut file = std::fs::File::create(&partial)?;
            let mut buffer = vec![0; 256 * 1024];
            let mut done = 0u64;
            loop {
                let read = reader.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                done += read as u64;
                if done > DOWNLOAD_LIMIT {
                    return Err(Error::TooLarge(DOWNLOAD_LIMIT));
                }
                verifier.update(&buffer[..read]);
                file.write_all(&buffer[..read])?;
                progress(done, total);
            }
            file.sync_all()?;
            verifier.finalize()?;
            Ok(())
        })();
        if let Err(error) = result {
            let _ = std::fs::remove_file(&partial);
            return Err(error);
        }
        std::fs::rename(&partial, &path)?;
        // Earlier Downloads Are No Longer Needed.
        for entry in std::fs::read_dir(folder)?.flatten() {
            if entry.path() != path {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        Ok(path)
    }

    /// A reader over `address` and its length when known.
    fn open(&self, address: &str) -> Result<(Box<dyn Read>, Option<u64>)> {
        if let Some(path) = local_path(address) {
            let file = std::fs::File::open(path)?;
            let length = file.metadata().ok().map(|metadata| metadata.len());
            return Ok((Box::new(file), length));
        }
        if !(address.starts_with("https://") || address.starts_with("http://")) {
            return Err(Error::Feed(format!("unsupported address {address:?}")));
        }
        let client = reqwest::blocking::Client::builder()
            .user_agent(&self.agent)
            .connect_timeout(TIMEOUT)
            .timeout(Duration::from_secs(300))
            .build()?;
        let response = client.get(address).send()?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(Error::Network(format!("nothing is published at {address}")));
        }
        let response = response.error_for_status()?;
        let length = response.content_length();
        Ok((Box::new(response), length))
    }
}

/// The file name at the end of `url`, refused unless it is a plain name.
pub fn file_name(url: &str) -> Result<String> {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let name = path.rsplit('/').next().unwrap_or_default();
    let plain =
        !name.is_empty() && !name.starts_with('.') && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    if plain { Ok(name.to_owned()) } else { Err(Error::Feed(format!("the update address {url:?} does not end in a file name"))) }
}

/// The path a `file://` address names.
fn local_path(address: &str) -> Option<PathBuf> {
    url::Url::parse(address).ok()?.to_file_path().ok()
}
mod controller;
pub(crate) use controller::{Restart, Updates, finish};

#[cfg(test)]
pub(crate) use policy::PolicySource;
