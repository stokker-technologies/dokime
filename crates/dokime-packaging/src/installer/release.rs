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
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

// Third Party Imports
use semver::Version;
use serde::Deserialize;

// Local Imports
use super::{
    Error, Observer, distribution,
    download::{Downloader, Partial, Source},
};

/* === Constants === */

const METADATA_MAX_BYTES: usize = 1024 * 1024;

// The Mutable Prerelease Channel Whose Distribution Metadata Supplies Its Dokime Version.
pub const NIGHTLY: &str = "nightly";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub struct Release {
    downloader: Downloader,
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
        let downloader = Downloader::new()?;
        let repository = env!("CARGO_PKG_REPOSITORY")
            .strip_prefix("https://github.com/")
            .ok_or_else(|| Error::Invalid("Rebuild the CLI With Its GitHub Repository URL".into()))?;
        let url = reqwest::Url::parse(&format!("https://api.github.com/repos/{repository}/releases/tags/{tag}"))
            .map_err(|error| Error::Invalid(error.to_string()))?;
        let bytes = metadata(&downloader, &url, "release details", observer).await?;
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
        Self::open(downloader, assets, cache_root()?, observer).await
    }

    async fn open(
        downloader: Downloader, assets: BTreeMap<String, reqwest::Url>, cache: PathBuf, observer: &mut Observer<'_>,
    ) -> Result<Self, Error> {
        let sums_url = assets.get("SHA256SUMS").ok_or_else(|| Error::Invalid("release has no SHA256SUMS".into()))?;
        let bytes = metadata(&downloader, sums_url, "checksums", observer).await?;
        let sums = distribution::checksums(&bytes)?;
        fs::create_dir_all(&cache)?;
        Ok(Self { downloader, assets, sums, cache })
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
        let source = Source {
            url,
            label,
            maximum,
            sha256: Some(expected),
        };
        // An Interrupted Download Stays Here for the Next Run.
        let partial = self.cache.join(format!("{}.part", expected.to_ascii_lowercase()));
        let mut partial = Partial::open(&partial)?;
        self.downloader.fetch(&source, &mut partial, observer).await?;
        partial.publish(&cached)
    }
}

/* === Public Functions === */

/* === Private Functions === */

async fn metadata(downloader: &Downloader, url: &reqwest::Url, label: &str, observer: &mut Observer<'_>) -> Result<Vec<u8>, Error> {
    let source = Source {
        url,
        label,
        maximum: METADATA_MAX_BYTES,
        sha256: None,
    };
    let mut partial = Partial::default();
    downloader.fetch(&source, &mut partial, observer).await?;
    Ok(partial.into_bytes())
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
    use super::*;

    #[test]
    fn nightly_selects_exactly_one_native_kit() {
        let mut release = Release {
            downloader: Downloader::new().unwrap(),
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
}
