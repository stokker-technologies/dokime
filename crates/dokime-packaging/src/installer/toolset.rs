/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Fetch the NSIS Toolset Where the Bundler Looks for It.
//
// The Bundler Would Download These Files Itself, Silently and Without a Timeout. It Validates What It Finds and
// Falls Back to Its Own Download, So Outdated Pins Cost Progress Output, Never a Working Installer.

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

// Third Party Imports

// Local Imports
use super::{
    Error, Observer, distribution,
    download::{Downloader, Partial, Source},
};

/* === Constants === */

const ARCHIVE_MAX_BYTES: usize = 16 * 1024 * 1024;

const MEMBER_MAX_BYTES: u64 = 16 * 1024 * 1024;

const MIRRORS: [&str; 2] = ["TAURI_BUNDLER_TOOLS_GITHUB_MIRROR", "TAURI_BUNDLER_TOOLS_GITHUB_MIRROR_TEMPLATE"];

// Mirrors the Pins of the tauri-bundler Version Named in the Test Below.
const COMPILER: Tool = Tool {
    label: "NSIS",
    url: "https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.13/nsis-3.13.zip",
    sha256: "ba63dffc4410ee89193e1cb5a41989991bd77c61068da17e3156d136b7b0b3d8",
    root: "nsis-3.13",
    directory: "NSIS-3.13",
    members: &[("NSIS.exe", "78e17de55fa013be7620487e85b6676c204c6c51d7ebabb74ee8a9cfce6252a0")],
};

const PLUGINS: Tool = Tool {
    label: "NSIS plugins",
    url: "https://github.com/tauri-apps/nsis-tauri-utils/releases/download/nsis_tauri_utils-v0.6.1/nsis_tauri_utils.zip",
    sha256: "83aede92017ac290a7f2bd606b01950cab2c0e88093d5f2dc9d2ae83bd94db96",
    root: "",
    directory: "NSIS-plugins/nsis_tauri_utils-0.6.1",
    members: &[
        ("Plugins/x86-unicode/nsis_tauri_utils.dll", "fc918620b9b0cf5166bf2d341e961c60a10b27161f668225e6bff41e5371a8b9"),
        ("Plugins/x86-ansi/nsis_tauri_utils.dll", "f4987cf181a1b52dcdce0fc0ce5e1674bee9b6d10bda9bfd69e136b36d517014"),
        ("Plugins/amd64-unicode/nsis_tauri_utils.dll", "5dc24f5ceb783d7e90bfbe62548cfbb059b1cb9ad7618cbdbfa28fa5d3b992d6"),
    ],
};

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

struct Tool {
    label: &'static str,
    url: &'static str,
    sha256: &'static str,
    /// Folder Inside the Archive Holding the Tool; Empty for the Archive Itself.
    root: &'static str,
    directory: &'static str,
    members: &'static [(&'static str, &'static str)],
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Tool {
    fn present(&self, directory: &Path) -> bool {
        self.members.iter().all(|(name, digest)| fs::read(directory.join(name)).is_ok_and(|bytes| distribution::digest(&bytes) == *digest))
    }

    async fn install(&self, downloader: &Downloader, tools: &Path, observer: &mut Observer<'_>) -> Result<(), Error> {
        let directory = tools.join(self.directory);
        if self.present(&directory) {
            return Ok(());
        }
        let url = reqwest::Url::parse(self.url).map_err(|error| Error::Invalid(error.to_string()))?;
        let source = Source {
            url: &url,
            label: self.label,
            maximum: ARCHIVE_MAX_BYTES,
            sha256: Some(self.sha256),
        };
        let mut partial = Partial::default();
        downloader.fetch(&source, &mut partial, observer).await?;
        let parent = directory.parent().unwrap_or(tools);
        fs::create_dir_all(parent)?;
        let staged = tempfile::tempdir_in(parent)?;
        let extracted = staged.path().join("archive");
        distribution::extract(&partial.into_bytes(), &extracted, MEMBER_MAX_BYTES)?;
        match fs::remove_dir_all(&directory) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        fs::rename(extracted.join(self.root), &directory)?;
        Ok(())
    }
}

/* === Public Functions === */

pub(super) async fn prepare(observer: &mut Observer<'_>) -> Result<(), Error> {
    // The Bundler Alone Knows How to Address a Configured Mirror.
    if MIRRORS.iter().any(|name| env::var_os(name).is_some()) {
        return Ok(());
    }
    let Some(cache) = env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|path| path.is_absolute()) else {
        return Ok(());
    };
    install(&cache.join("tauri"), compiler_installed(), observer).await
}

/* === Private Functions === */

async fn install(tools: &Path, compiler_installed: bool, observer: &mut Observer<'_>) -> Result<(), Error> {
    let downloader = Downloader::new()?;
    if !compiler_installed {
        COMPILER.install(&downloader, tools, observer).await?;
    }
    PLUGINS.install(&downloader, tools, observer).await
}

// The Bundler Prefers an Installed Compiler Over Its Own Toolset.
fn compiler_installed() -> bool {
    let directories = match env::var_os("NSIS_PATH") {
        Some(path) => vec![PathBuf::from(path)],
        None => env::var_os("PATH").map(|path| env::split_paths(&path).collect()).unwrap_or_default(),
    };
    directories.iter().any(|directory| directory.join("makensis.exe").is_file())
}

/* === Tests === */

#[cfg(test)]
mod tests {
    #[cfg(target_os = "windows")]
    use super::*;

    #[test]
    fn pins_follow_the_bundler() {
        let lock: toml::Value = toml::from_str(include_str!("../../../../Cargo.lock")).unwrap();
        let bundler = lock["package"].as_array().unwrap().iter().find(|package| package["name"].as_str() == Some("tauri-bundler")).unwrap();
        assert_eq!(bundler["version"].as_str(), Some("2.11.1"), "Compare COMPILER and PLUGINS With the Bundler's nsis/mod.rs");
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn bundler_downloads_nothing_after_preparation() -> Result<(), Error> {
        use super::super::{fixtures, publish};

        let source = tempfile::tempdir()?;
        fixtures::kit(source.path())?;
        let manifest = source.path().join("installer.toml");
        fs::write(
            &manifest,
            "[installer]\nversion='1.2.3'\nidentifier='com.example.testhub'\nformats=['nsis']\n[dokime]\nversion='1.2.3'\n",
        )?;
        let mut options = fixtures::options();
        options.artifacts = Some(source.path().to_owned());
        options.output = source.path().join("output");
        // Use the Downloaded Compiler Even Where One Is Installed, Then Point the Bundler's Own Downloads Nowhere.
        // SAFETY: Nextest Gives This Test Its Own Process.
        unsafe {
            env::remove_var("NSIS_PATH");
            env::set_var("PATH", "");
        }
        let mut observer = Observer::default();
        let prepared = super::super::prepare(&manifest, &options, &mut observer).await?;
        prepare(&mut observer).await?;
        unsafe { env::set_var(MIRRORS[0], "https://127.0.0.1:9") };
        let outputs = publish(prepared, &options, &mut observer)?;
        assert_eq!(outputs.len(), 1);
        assert!(outputs[0].is_file());
        Ok(())
    }
}
