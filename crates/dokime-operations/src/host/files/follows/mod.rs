/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// File Follow Operations

/* === Modules === */

pub mod close;
pub mod open;
pub mod read;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

// Third Party Imports
use harmos_runtime::storage::sources::Location;

// Local Imports
use crate::host::files::captures::CaptureSettings;
use crate::host::files::sources::{self, Change, Cursor, Source, Sources};
use crate::{Error, Result};
use dokime_protocol::host::files::FollowedChunk;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Open Follows, Each Owned by the Plugin That Opened It and Forgotten When That Plugin Stops.
pub struct Follows {
    settings: CaptureSettings,
    sources: Arc<Sources>,
    open: Mutex<BTreeMap<u64, Entry>>,
    next: AtomicU64,
}

struct Entry {
    plugin: String,
    follow: Arc<tokio::sync::Mutex<Follow>>,
}

/// A Followed Source and Where Each of Its Files Was Read Up To.
struct Follow {
    source: Source,
    cursors: BTreeMap<String, Cursor>,
    /// Whether the Source Has Outgrown the File Limit, So Only Its Newest Files Are Read.
    bounded: bool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Follows {
    pub fn new(settings: CaptureSettings, sources: Arc<Sources>) -> Self {
        Self {
            settings,
            sources,
            open: Mutex::new(BTreeMap::new()),
            next: AtomicU64::new(1),
        }
    }
    /// Forgets Every Follow a Stopped Plugin Left Open.
    pub fn forget(&self, plugin: &str) {
        self.lock().retain(|_, entry| entry.plugin != plugin);
    }
    // Files That Exist Now Start at Their Current End; Files That Appear Later Start at 0.
    async fn start(&self, action: &str, plugin: &str, source: Option<Source>) -> Result<u64> {
        let source = sources::source(action, source)?;
        let cursors = self
            .list(action, plugin, &source)
            .await?
            .files
            .into_iter()
            .map(|file| {
                let cursor = Cursor {
                    identity: file.identity,
                    offset: file.size,
                };
                (file.path, cursor)
            })
            .collect();
        let identifier = self.next.fetch_add(1, Ordering::Relaxed);
        let follow = Arc::new(tokio::sync::Mutex::new(Follow { source, cursors, bounded: false }));
        self.lock().insert(identifier, Entry { plugin: plugin.to_owned(), follow });
        Ok(identifier)
    }
    /// The Bytes Each File Gained Since the Previous Read, Sharing `budget` Bytes Across the Selection.
    ///
    /// Cursors advance only once every chunk is read, so a failed read loses nothing.
    async fn take(&self, action: &str, plugin: &str, identifier: u64, budget: usize) -> Result<Vec<FollowedChunk>> {
        let follow = self.entry(action, plugin, identifier)?;
        let mut follow = follow.lock().await;
        let sources::Listing { files, left } = self.list(action, plugin, &follow.source).await?;
        if !left.is_empty() && !follow.bounded {
            follow.bounded = true;
            tracing::warn!(
                plugin,
                files = files.len() + left.len(),
                "{action}: Following Only the Newest Files Within the Host's Capture File Limit"
            );
        }
        let mut chunks = Vec::new();
        let mut cursors = follow.cursors.clone();
        // A File Leaving a Newest Selection, or Left Out by the File Limit, Still Exists, So Only Other Files Report Vanished.
        let listed = files.iter().map(|file| file.path.as_str()).collect::<BTreeSet<_>>();
        let gone = cursors.keys().filter(|path| !listed.contains(path.as_str())).cloned().collect::<Vec<_>>();
        for path in gone {
            cursors.remove(&path);
            if !follow.source.newest && !left.contains(&path) {
                chunks.push(chunk(&follow.source, &path, Vec::new(), Some(Change::Vanished)));
            }
        }
        let share = (budget / files.len().max(1)) as u64;
        let limit = share.min(self.settings.read_limit_bytes).max(1);
        for file in files {
            let cursor = cursors.get(&file.path);
            let read = self.sources.read_since(plugin, &follow.source, &file, cursor, limit).await;
            let read = read.map_err(|error| sources::failure(action, error))?;
            if read.change == Some(Change::Vanished) {
                if cursors.remove(&file.path).is_some() {
                    chunks.push(chunk(&follow.source, &file.path, Vec::new(), read.change));
                }
                continue;
            }
            if !read.data.is_empty() || read.change.is_some() {
                chunks.push(chunk(&follow.source, &file.path, read.data.to_vec(), read.change));
            }
            cursors.insert(file.path, read.cursor);
        }
        follow.cursors = cursors;
        Ok(chunks)
    }
    fn end(&self, action: &str, plugin: &str, identifier: u64) -> Result<()> {
        self.entry(action, plugin, identifier)?;
        self.lock().remove(&identifier);
        Ok(())
    }
    fn entry(&self, action: &str, plugin: &str, identifier: u64) -> Result<Arc<tokio::sync::Mutex<Follow>>> {
        let open = self.lock();
        let entry = open.get(&identifier).filter(|entry| entry.plugin == plugin);
        let entry = entry.ok_or_else(|| Error::NotFound(format!("{action}: Select a Follow This Plugin Opened and Has Not Closed")))?;
        Ok(entry.follow.clone())
    }
    async fn list(&self, action: &str, plugin: &str, source: &Source) -> Result<sources::Listing> {
        let files = self.sources.list(plugin, source).await.map_err(|error| sources::failure(action, error))?;
        Ok(sources::newest(files, self.settings.maximum_files))
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<u64, Entry>> {
        self.open.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/* === Public Functions === */

/* === Private Functions === */

// A Single-File Source Names Its File by the Path the Plugin Followed.
fn chunk(source: &Source, path: &str, data: Vec<u8>, change: Option<Change>) -> FollowedChunk {
    let path = match (path, &source.location) {
        ("", Some(Location::Plugin(root) | Location::Host(root) | Location::Ftp(root))) => root.clone(),
        ("", Some(Location::Ssh(location))) => location.path.clone(),
        _ => path.to_owned(),
    };
    FollowedChunk {
        path,
        data,
        change: change.map(|change| sources::reason(change) as i32),
    }
}

/* === Tests === */
