/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Plugins Folder: the Host Root's Plugin List

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fmt::Display,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Weak},
    time::{Duration, SystemTime},
};

// Third Party Imports
use harmos_operations::plugins::{Delete, List};
use harmos_protocol::host::{PluginEntry, PluginsDeleteRequest, PluginsListRequest, plugin_placement};
use harmos_protocol::model::SettingValues;
use harmos_runtime::plugin::manager::{Install, InstallSource};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

// Local Imports
use super::{Host, lock};
use crate::{Error, Result};
use dokime_operations::host::{Context, PluginEdit};
use dokime_packaging::{bundle, installation};

/* === Constants === */

/// The Host Root's Plugin Bundles: Adding a Bundle Installs It, Removing It Uninstalls It.
pub use dokime_storage::PLUGINS as FOLDER;
/// Where Harmos Unpacks Verified Bundles Inside the Plugins Folder; Disposable and Reused Across Starts.
pub(crate) const UNPACKED: &str = ".installed";
/// The `settings.toml` Table Holding Each Entry's Saved State, Keyed by Entry Name.
const SAVED: &str = "plugins";
const INSTALLATION_ORIGIN: &str = "installation";
const EXTENSION: &str = "dokime";
/// How Often the Folders Are Checked for Added, Changed or Removed Bundles.
const SCAN: Duration = Duration::from_secs(2);
/// The Health Entry Shown While Scans Keep Failing.
const SCAN_FAILURE: &str = "plugins/scan";

/* === Macros === */

/* === Type Aliases === */

/// A Bundle's Identity and Digest, and Its Bytes When They Were Read Now.
type ReadBundle = (String, Vec<u8>, Option<Vec<u8>>);

/* === Structs === */

/// One Entry's State in `settings.toml`; Bundle Contents Stay in the Plugins Folder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// The Bundle File in the Plugins Folder That Backs This Entry.
    #[serde(skip_serializing_if = "Option::is_none")]
    bundle: Option<String>,
    /// The Address of a Plugin Served Elsewhere.
    #[serde(skip_serializing_if = "Option::is_none")]
    address: Option<String>,
    enabled: bool,
    #[serde(with = "dokime_storage::settings::message::option", skip_serializing_if = "Option::is_none")]
    settings: Option<SettingValues>,
}

/// A Bundle File as Last Read; a File That Failed Verification Keeps Its Failure Until It Changes.
#[derive(Clone)]
struct Scanned {
    length: u64,
    modified: Option<SystemTime>,
    read: std::result::Result<(String, Vec<u8>), String>,
}

/// A Bundle the Folders Ask For, Under the Entry Name It Runs As.
struct Wanted {
    path: PathBuf,
    digest: Vec<u8>,
    origin: &'static str,
    /// The Bundle's Bytes When This Scan Read Them, So an Install Reads the File Only Once.
    bytes: Option<Vec<u8>>,
}

/// What One Watcher Remembers Between Scans.
#[derive(Default)]
pub(crate) struct Folders {
    files: HashMap<PathBuf, Scanned>,
    refused: BTreeSet<PathBuf>,
    /// Entry Names the Folders Backed at the Last Scan, With Their Bundle Digests.
    backed: BTreeMap<String, Vec<u8>>,
    /// Scans Failed Since the Last One That Succeeded.
    failed: u32,
}

/// A Plugin Entry an Earlier Root's Plugin Registry Held.
pub(super) struct Adopted {
    pub name: String,
    pub entry: PluginEntry,
    /// The Byte Length of a Managed Entry's Stored Bundle.
    pub length: u64,
    pub settings: Option<SettingValues>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Default for Saved {
    fn default() -> Self {
        Self {
            bundle: None,
            address: None,
            enabled: true,
            settings: None,
        }
    }
}

impl Host {
    /// Install Every Plugin the Host Root and Installation Folder Name, Then Follow the Folders.
    pub(super) async fn start_plugin_folders(&self) {
        let mut folders = Folders::default();
        let installed = self.scan_or_retry(&mut folders, true).await;
        // Follow the Folders Only While a Host Is Assembled: Holding the Assembly Between Scans Would Keep the
        // Root, Its Backend and Its Plugins Alive After the Last Caller Dropped Its Host.
        let Some(assembly) = self.assembly.as_ref().map(Arc::downgrade) else { return };
        let idle = Self { assembly: None, ..self.clone() };
        // The Host Serves Once Its Entries Are Installed; Each Plugin Shows Starting Until It Is Ready, and All Start Together.
        let readiness = idle.clone();
        let started = self.executions.spawn(async move {
            let began = std::time::Instant::now();
            let mut starting = tokio::task::JoinSet::new();
            for (name, path) in installed {
                let host = readiness.clone();
                starting.spawn(async move {
                    if let Err(error) = host.await_plugin_ready(&name).await {
                        host.report_plugin_admission_failure(&path, format!("Start {name}: {error}"));
                    }
                });
            }
            let mut changes = readiness.changes();
            loop {
                tokio::select! {
                    next = starting.join_next() => if next.is_none() { break },
                    changed = changes.changed() => if changed.is_err() || readiness.is_shutting_down() { return },
                }
            }
            tracing::info!(ms = began.elapsed().as_millis() as u64, "Folder Plugins Started");
        });
        if let Err(error) = started {
            tracing::error!(%error, "Start the Folder Plugins");
        }
        let watched = self.executions.spawn(async move {
            // Changes Only Wake the Loop to Notice Shutdown; Scans Keep Their Own Pace However Busy the Host Is.
            let mut changes = idle.changes();
            let mut scans = tokio::time::interval(SCAN);
            scans.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            scans.tick().await;
            loop {
                let scan = tokio::select! {
                    _ = scans.tick() => true,
                    _ = changes.changed() => false,
                };
                if idle.is_shutting_down() {
                    break;
                }
                let Some(assembly) = assembly.upgrade() else { break };
                if !scan {
                    continue;
                }
                let host = Self { assembly: Some(assembly), ..idle.clone() };
                host.scan_or_retry(&mut folders, false).await;
            }
        });
        if let Err(error) = watched {
            tracing::error!(%error, "Follow the Plugins Folder");
        }
    }

    /// Scan the Folders, Leaving a Failed Scan to the Next One: It Says Nothing About a Bundle, and One Slow Read, Such
    /// as the First After the Computer Slept, Is Not a Fault. Health Shows a Repeated Failure Until a Scan Succeeds.
    async fn scan_or_retry(&self, folders: &mut Folders, starting: bool) -> Vec<(String, PathBuf)> {
        let scanned = self.scan_plugin_folders(folders, starting).await;
        folders.failed = if scanned.is_ok() { 0 } else { folders.failed.saturating_add(1) };
        if let Err(error) = &scanned {
            match folders.failed {
                1 => tracing::warn!(%error, "Scan the Plugins Folder: Retrying"),
                2 => tracing::error!(%error, "Scan the Plugins Folder: Still Failing"),
                _ => {}
            }
        }
        if let Ok(mut failures) = lock(&self.plugin_admission_failures) {
            failures.retain(|(name, _)| name != SCAN_FAILURE);
            if let Err(error) = &scanned
                && folders.failed > 1
            {
                failures.push((SCAN_FAILURE.into(), format!("Scan the Plugins Folder: {error}")));
            }
        }
        scanned.unwrap_or_default()
    }

    /// Bring the Live Entries in Line With the Folders; Returns the Enabled Entries It Installed and Their Bundles.
    async fn scan_plugin_folders(&self, folders: &mut Folders, starting: bool) -> Result<Vec<(String, PathBuf)>> {
        let context = self.plugin_context("Scan the Plugins Folder")?;
        let _edit = context.plugin_folder.clone().lock_owned().await;
        let mut saved = self.saved_plugins()?;
        let mut wanted = self.wanted_plugins(folders, &mut saved)?;
        let entries: BTreeMap<String, PluginEntry> = context
            .operations
            .call_protobuf::<List>(PluginsListRequest { at: None })
            .await?
            .entries
            .into_iter()
            .map(|entry| (entry.name.clone(), entry))
            .collect();
        // Bundles Install Together: Each Is Read, Verified and Unpacked Beside the Others.
        let mut installing = tokio::task::JoinSet::new();
        for (name, wanted) in &mut wanted {
            let current = entries.get(name);
            let replaced = match current.and_then(|entry| entry.placement.as_ref()?.kind.as_ref()) {
                None => false,
                Some(plugin_placement::Kind::Managed(managed)) if managed.sha256 == wanted.digest => continue,
                Some(plugin_placement::Kind::Managed(_)) => true,
                Some(_) => {
                    self.report_plugin_admission_failure(&wanted.path, format!("Entry {name} Is a Remote Plugin; Remove It First"));
                    continue;
                }
            };
            let host = self.clone();
            let (name, path, origin, bytes) = (name.clone(), wanted.path.clone(), wanted.origin, wanted.bytes.take());
            let entry = saved.get(&name).cloned().unwrap_or_default();
            installing.spawn(async move {
                let installed = async {
                    // A Bundle Swapped in the Folder Restarts Its Entry Under the Same Name.
                    if replaced {
                        host.remove_plugin(&name).await?;
                    }
                    let bytes = match bytes {
                        Some(bytes) => bytes,
                        None => tokio::fs::read(&path).await?,
                    };
                    host.install_plugin(&name, InstallSource::Bundle(bytes), &entry, origin).await
                }
                .await;
                match installed {
                    Ok(()) => entry.enabled.then_some((name, path)),
                    Err(error) => {
                        host.report_plugin_admission_failure(&path, error);
                        None
                    }
                }
            });
        }
        let installed = installing.join_all().await.into_iter().flatten().collect::<Vec<_>>();
        // Remote Entries Have No File; They Return at Start From Their Saved Address.
        if starting && self.policy.allows_plugin_install() {
            for (name, entry) in &saved {
                let Some(address) = &entry.address else { continue };
                if entries.contains_key(name) || wanted.contains_key(name) {
                    continue;
                }
                match self.install_plugin(name, InstallSource::Remote(address.clone()), entry, "").await {
                    Ok(()) => {}
                    Err(error) => self.report_plugin_admission_failure(&self.plugins_folder(), format!("Connect {name}: {error}")),
                }
            }
        }
        // A Bundle Removed From the Folders Removes the Entry It Backed.
        for name in folders.backed.keys() {
            if wanted.contains_key(name) || !entries.contains_key(name) {
                continue;
            }
            if let Err(error) = self.remove_plugin(name).await {
                self.report_plugin_admission_failure(&self.plugins_folder(), format!("Remove {name}: {error}"));
            }
        }
        folders.backed = wanted.into_iter().map(|(name, wanted)| (name, wanted.digest)).collect();
        if starting || !installed.is_empty() {
            context.host.refresh_plugin_states().await?;
        }
        Ok(installed)
    }

    async fn install_plugin(&self, name: &str, source: InstallSource, saved: &Saved, origin: &str) -> Result<()> {
        let manager = self
            .executions
            .inner
            .library_plugins
            .get()
            .ok_or_else(|| Error::Invalid("Install Plugin: Assemble the Plugin Manager".into()))?;
        let install = Install {
            name: name.into(),
            source,
            enabled: saved.enabled,
            origin: origin.into(),
            settings: saved.settings.clone().unwrap_or_default(),
        };
        manager.install(install).await.map_err(|source| Error::Invalid(format!("Install Plugin {name}: {source}")))?;
        Ok(())
    }

    /// Every Bundle the Installation and Plugins Folders Hold, by Entry Name; the Plugins Folder Wins a Shared Name.
    ///
    /// Choices Saved Under an Earlier Name for the Same Bundle Move to the Name Its Identity Runs As.
    fn wanted_plugins(&self, folders: &mut Folders, saved: &mut BTreeMap<String, Saved>) -> Result<BTreeMap<String, Wanted>> {
        let claimed: HashMap<String, String> =
            saved.iter().filter_map(|(name, entry)| Some((entry.bundle.clone()?, name.clone()))).collect();
        let mut renamed = false;
        let mut sources = Vec::new();
        match self.installation_directory() {
            Ok(directory) => sources.push((directory.join(installation::PLUGINS), INSTALLATION_ORIGIN)),
            Err(error) => self.report_plugin_admission_failure(Path::new(installation::PLUGINS), error),
        }
        sources.push((self.plugins_folder(), ""));
        let listed: Vec<(&'static str, Vec<PathBuf>)> = sources
            .into_iter()
            .map(|(directory, origin)| {
                let paths = bundles(&directory).unwrap_or_else(|error| {
                    self.report_plugin_admission_failure(&directory, error);
                    Vec::new()
                });
                // Refuse user files once per path before they can shadow a shipped plugin.
                if origin.is_empty()
                    && let Err(error) = self.policy.require_plugin_install()
                {
                    let refused = paths.into_iter().collect::<BTreeSet<_>>();
                    for path in refused.difference(&folders.refused) {
                        self.report_plugin_failure(path, error.to_string());
                    }
                    folders.refused = refused;
                    return (origin, Vec::new());
                }
                (origin, paths)
            })
            .collect();
        let mut read = self.read_bundles(folders, listed.iter().flat_map(|(_, paths)| paths));
        let mut wanted = BTreeMap::new();
        let mut seen = HashSet::new();
        for (origin, paths) in listed {
            let mut named = BTreeMap::new();
            for path in paths {
                seen.insert(path.clone());
                let Some((identity, digest, bytes)) = read.remove(&path) else { continue };
                let file = path.file_name().and_then(|file| file.to_str()).unwrap_or_default();
                // A Client May Name an Entry Itself; Only Names Earlier Releases Generated Move to the Identifier.
                let claim = claimed.get(file).filter(|_| origin.is_empty());
                let name = match claim {
                    Some(name) if !generated_entry_name(name) => name.clone(),
                    _ => identity.clone(),
                };
                for earlier in claim.cloned().into_iter().chain([hashed_entry_name(&identity)]) {
                    if earlier != name
                        && generated_entry_name(&earlier)
                        && let Some(entry) = saved.remove(&earlier)
                    {
                        saved.entry(name.clone()).or_insert(entry);
                        renamed = true;
                    }
                }
                if named.insert(name.clone(), path.clone()).is_some() {
                    self.report_plugin_admission_failure(&path, format!("Another Bundle Here Also Installs {identity}; Keep One"));
                    continue;
                }
                wanted.insert(name, Wanted { path, digest, origin, bytes });
            }
        }
        folders.files.retain(|path, _| seen.contains(path));
        if renamed {
            self.store.host_settings().save(SAVED, saved)?;
        }
        Ok(wanted)
    }

    /// Each Bundle's Identity and Digest, With Its Bytes When It Was Read Now; a File Is Read Again Only When It Changed.
    ///
    /// Changed files are read and verified in parallel, each once.
    fn read_bundles<'a>(&self, folders: &mut Folders, paths: impl Iterator<Item = &'a PathBuf>) -> HashMap<PathBuf, ReadBundle> {
        let mut known = HashMap::new();
        let mut changed = Vec::new();
        for path in paths {
            let metadata = match fs::metadata(path) {
                Ok(metadata) => metadata,
                Err(error) => {
                    self.report_plugin_admission_failure(path, error);
                    continue;
                }
            };
            let (length, modified) = (metadata.len(), metadata.modified().ok());
            match folders.files.get(path) {
                Some(scanned) if scanned.length == length && scanned.modified == modified => {
                    if let Ok((identity, digest)) = &scanned.read {
                        known.insert(path.clone(), (identity.clone(), digest.clone(), None));
                    }
                }
                _ => changed.push((path.clone(), length, modified)),
            }
        }
        let loaded = std::thread::scope(|scope| {
            let reads = changed
                .iter()
                .map(|(path, ..)| {
                    scope.spawn(move || {
                        let bytes = fs::read(path).map_err(|error| error.to_string())?;
                        let identity = bundle::read(&bytes).map_err(|error| error.to_string())?.manifest().identity.name.clone();
                        Ok::<_, String>((identity, Sha256::digest(&bytes).to_vec(), bytes))
                    })
                })
                .collect::<Vec<_>>();
            reads
                .into_iter()
                .map(|read| read.join().unwrap_or_else(|_| Err("Read Plugin Bundle: The Reader Panicked".into())))
                .collect::<Vec<_>>()
        });
        for ((path, length, modified), loaded) in changed.into_iter().zip(loaded) {
            let read = loaded.as_ref().map(|(identity, digest, _)| (identity.clone(), digest.clone())).map_err(Clone::clone);
            folders.files.insert(path.clone(), Scanned { length, modified, read });
            match loaded {
                Ok((identity, digest, bytes)) => {
                    known.insert(path, (identity, digest, Some(bytes)));
                }
                Err(error) => self.report_plugin_admission_failure(&path, error),
            }
        }
        known
    }

    /// Install or Upgrade the Bundle Staged in the Plugins Folder, Under the Plugin Identifier It Declares.
    ///
    /// The bundle takes its place in the folder before it starts, so the folder always names what should run. The
    /// running bundle stops first; when the new one fails to become ready, the bundle the folders held before returns.
    /// The caller holds [`Context::plugin_folder`].
    pub(crate) async fn install_bundle(&self, staged: &Path, name: &str, enabled: bool) -> Result<PluginEntry> {
        let bytes = fs::read(staged)?;
        let identity = match bundle::read(&bytes) {
            Ok(opened) => opened.manifest().identity.name.clone(),
            Err(error) => {
                remove(staged)?;
                return Err(Error::Invalid(format!("Install Plugin: {error}")));
            }
        };
        if !name.is_empty() && name != identity {
            remove(staged)?;
            return Err(Error::Invalid(format!("Install Plugin {name}: The Bundle Installs {identity}; Install It Under That Name")));
        }
        if self.executions.uses_plugin(&identity)? {
            remove(staged)?;
            return Err(Error::Invalid(format!("Install Plugin {identity}: Cancel Its Active Executions and Await Cleanup")));
        }
        let mut saved = self.saved_plugins()?;
        let file = format!("{}.{EXTENSION}", file_stem(&identity));
        let path = self.plugins_folder().join(&file);
        let kept = self.plugins_folder().join(format!(".{file}.previous"));
        let had_previous = path.is_file();
        if had_previous {
            fs::rename(&path, &kept)?;
        }
        if let Err(error) = fs::rename(staged, &path) {
            if had_previous {
                fs::rename(&kept, &path)?;
            }
            remove(staged)?;
            return Err(error.into());
        }
        let wanted = Saved {
            bundle: Some(file),
            address: None,
            enabled,
            settings: saved.get(&identity).and_then(|entry| entry.settings.clone()),
        };
        let installed = self.run_bundle(&identity, bytes, &wanted, "").await;
        if let Err(error) = installed {
            let restored = async {
                remove(&path)?;
                if had_previous {
                    fs::rename(&kept, &path)?;
                }
                // The Folders Decide What Returns: the Earlier Bundle Here, or the One the Installation Ships.
                match self.wanted_plugins(&mut Folders::default(), &mut saved)?.remove(&identity) {
                    Some(previous) => {
                        let choices = saved.get(&identity).cloned().unwrap_or_default();
                        let bytes = match previous.bytes {
                            Some(bytes) => bytes,
                            None => fs::read(&previous.path)?,
                        };
                        self.run_bundle(&identity, bytes, &choices, previous.origin).await.map(drop)
                    }
                    None => self.remove_entry(&identity).await,
                }
            }
            .await;
            return Err(match restored {
                Ok(()) => error,
                Err(restore) => Error::Invalid(format!("{error}; Restoring the Earlier Bundle Also Failed: {restore}")),
            });
        }
        remove(&kept)?;
        saved.insert(identity, wanted);
        self.store.host_settings().save(SAVED, &saved)?;
        installed
    }

    /// Replace Whatever Runs Under `name` With This Bundle, Then Wait Until an Enabled Entry Is Ready.
    async fn run_bundle(&self, name: &str, bytes: Vec<u8>, saved: &Saved, origin: &str) -> Result<PluginEntry> {
        self.remove_entry(name).await?;
        self.install_plugin(name, InstallSource::Bundle(bytes), saved, origin).await?;
        if saved.enabled {
            self.await_plugin_ready(name).await?;
        }
        let context = self.plugin_context("Install Plugin")?;
        context.host.refresh_plugin_states().await?;
        lock(&self.plugins)?.get(name).cloned().ok_or_else(|| Error::Invalid(format!("Install Plugin {name}: The Entry Was Removed")))
    }

    /// Stop and Remove the Live Entry Named `name`, if There Is One.
    async fn remove_entry(&self, name: &str) -> Result<()> {
        let context = self.plugin_context("Remove Plugin")?;
        let listed = context.operations.call_protobuf::<List>(PluginsListRequest { at: None }).await?;
        let Some(entry) = listed.entries.into_iter().find(|entry| entry.name == name) else {
            return Ok(());
        };
        context
            .operations
            .call_protobuf::<Delete>(PluginsDeleteRequest {
                name: entry.name,
                expected_revision: entry.revision,
            })
            .await?;
        Ok(())
    }

    /// Keep an Applied Plugin Edit in the Plugins Folder and `settings.toml`.
    pub(crate) fn record_plugin(&self, edit: PluginEdit) -> Result<()> {
        let mut saved = self.saved_plugins()?;
        match edit {
            PluginEdit::Remote { name, address: Some(address), enabled } => {
                let entry = saved.entry(name).or_default();
                entry.enabled = enabled;
                if let Some(previous) = entry.bundle.take() {
                    remove(&self.plugins_folder().join(previous))?;
                }
                entry.address = Some(address);
            }
            // A Plugin That Registered Itself Ends With Its Process; Its Address Is Not Reconnected After a Restart.
            PluginEdit::Remote { name, address: None, .. } => {
                if saved.get(&name).is_some_and(|entry| entry.bundle.is_none()) {
                    saved.remove(&name);
                }
            }
            PluginEdit::Enabled { name, enabled } => saved.entry(name).or_default().enabled = enabled,
            PluginEdit::Settings { name, values } => saved.entry(name).or_default().settings = Some(values),
            PluginEdit::Removed { name } => {
                let entry = saved.remove(&name).unwrap_or_default();
                if let Some(file) = entry.bundle {
                    remove(&self.plugins_folder().join(file))?;
                }
                // A Bundle Dropped Into the Folder Has No Saved Entry; Find It by the Name Its Identity Runs As.
                for path in bundles(&self.plugins_folder())? {
                    if bundle::open(&path).is_ok_and(|opened| opened.manifest().identity.name == name) {
                        remove(&path)?;
                    }
                }
            }
        }
        self.store.host_settings().save(SAVED, &saved)?;
        Ok(())
    }

    fn saved_plugins(&self) -> Result<BTreeMap<String, Saved>> {
        Ok(self.store.host_settings().get(SAVED)?.unwrap_or_default())
    }

    pub(crate) fn plugins_folder(&self) -> PathBuf {
        self.root.join(FOLDER)
    }

    pub(super) fn plugin_context(&self, action: &str) -> Result<Arc<Context>> {
        self.executions
            .inner
            .context
            .get()
            .and_then(Weak::upgrade)
            .ok_or_else(|| Error::Invalid(format!("{action}: Assemble the Host Context")))
    }

    pub(super) fn report_plugin_admission_failure(&self, path: &Path, reason: impl Display) {
        self.report_plugin_failure(path, format!("Install Plugin {}: {reason}; Repair or Remove This Bundle", path.display()));
    }

    fn report_plugin_failure(&self, path: &Path, message: String) {
        tracing::error!(file = %path.display(), %message, "Plugin Admission Failed");
        if let Ok(mut failures) = super::lock(&self.plugin_admission_failures) {
            let name = format!("plugins/{}", path.display());
            match failures.iter_mut().find(|failure| failure.0 == name) {
                Some(failure) if !failure.1.contains(&message) => {
                    failure.1.push_str("; ");
                    failure.1.push_str(&message);
                }
                Some(_) => {}
                None => failures.push((name, message.clone())),
            }
        }
        if let Some(assembly) = &self.assembly {
            let event = harmos_protocol::host::status::Event {
                target: "dokime.plugins".into(),
                level: "ERROR".into(),
                fields: [("file".into(), path.display().to_string()), ("message".into(), message)].into(),
                ..Default::default()
            };
            if let Err(error) = assembly.status.record_log(event) {
                tracing::error!(%error, "Record Plugin Admission Failure");
            }
        }
    }
}

/* === Public Functions === */

/// Keep Each Adopted Entry as the Folders Would: a Bundle in the Plugins Folder Under Its Old Name, a Remote Address,
/// or Only the Saved Choices of a Shipped Bundle.
pub(super) fn adopt(
    root: &Path, settings: &dokime_storage::settings::Settings, adopted: Vec<Adopted>,
    stored: impl Fn(u64, &[u8]) -> Result<Option<Vec<u8>>>,
) -> Result<()> {
    let folder = root.join(FOLDER);
    fs::create_dir_all(&folder)?;
    let mut saved: BTreeMap<String, Saved> = settings.get(SAVED)?.unwrap_or_default();
    for Adopted { name, entry, length, settings } in adopted {
        let enabled = entry.value.as_ref().is_none_or(|value| value.enabled);
        match entry.placement.and_then(|placement| placement.kind) {
            Some(plugin_placement::Kind::Managed(managed)) => {
                let Some(bytes) = stored(length, &managed.sha256)? else {
                    tracing::warn!(plugin = %name, "Move Plugin: Its Bundle Is Gone; Install It Again");
                    continue;
                };
                let identity = match bundle::read(&bytes) {
                    Ok(opened) => opened.manifest().identity.name.clone(),
                    Err(error) => {
                        tracing::warn!(plugin = %name, %error, "Move Plugin: Its Bundle Is Unreadable; Install It Again");
                        continue;
                    }
                };
                if entry.origin == INSTALLATION_ORIGIN {
                    // The Installation Folder Still Ships This Bundle; Keep Only the Choices Made About It.
                    saved.insert(identity, Saved { enabled, settings, ..Saved::default() });
                    continue;
                }
                let file = format!("{}.{EXTENSION}", file_stem(&identity));
                let partial = folder.join(format!(".{file}.partial"));
                fs::write(&partial, &bytes)?;
                fs::rename(&partial, folder.join(&file))?;
                saved.insert(
                    name,
                    Saved {
                        bundle: Some(file),
                        enabled,
                        settings,
                        ..Saved::default()
                    },
                );
            }
            Some(plugin_placement::Kind::Remote(remote)) => {
                saved.insert(
                    name,
                    Saved {
                        address: Some(remote.url),
                        enabled,
                        settings,
                        ..Saved::default()
                    },
                );
            }
            _ => {}
        }
    }
    settings.save(SAVED, &saved)?;
    Ok(())
}

/// Remove the Plugins an Earlier Root Unpacked Beside Its Bundles; Harmos Unpacks Bundles Again Under `.installed`.
pub(super) fn clear_unpacked(root: &Path) -> Result<()> {
    let folder = root.join(FOLDER);
    for unpacked in fs::read_dir(&folder)? {
        let unpacked = unpacked?;
        if unpacked.file_type()?.is_dir() && unpacked.file_name() != UNPACKED {
            fs::remove_dir_all(unpacked.path())?;
        }
    }
    Ok(())
}

/* === Private Functions === */

/// The Entry Name Earlier Releases Gave a Bundle Identity: `plugin_` and the Hex of Its SHA-256's First 16 Bytes.
fn hashed_entry_name(identity: &str) -> String {
    let digest = Sha256::digest(identity.as_bytes());
    format!("plugin_{}", digest[..16].iter().map(|byte| format!("{byte:02x}")).collect::<String>())
}

/// Whether Earlier Releases Generated This Entry Name: `plugin_` and 32 Lowercase Hex Digits, Hashed or Random.
fn generated_entry_name(name: &str) -> bool {
    name.strip_prefix("plugin_").is_some_and(|hex| hex.len() == 32 && hex.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')))
}

/// The Bundle Files in One Folder, in Name Order; Hidden and Staged Files Are Skipped.
fn bundles(directory: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut files = Vec::new();
    for entry in entries {
        let path = entry?.path();
        let hidden = path.file_name().and_then(|name| name.to_str()).is_none_or(|name| name.starts_with('.'));
        if !hidden && path.is_file() && path.extension().is_some_and(|extension| extension == EXTENSION) {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// A File Name Stem Every Platform Accepts.
fn file_stem(name: &str) -> String {
    name.chars()
        .map(|character| if character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_') { character } else { '_' })
        .collect()
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{INSTALL_DISABLED, Policy};
    use crate::services::{self, growing_artifacts};
    use dokime_test_support::credentials;

    #[test]
    fn only_shipped_plugins_start_when_installs_are_disabled() -> std::result::Result<(), Box<dyn std::error::Error>> {
        credentials::run(Box::pin(async {
            crate::process::own_descendants()?;
            let profile = std::env::var("TEST_PROFILE").unwrap_or_else(|_| "dev".into());
            let target = if cfg!(windows) { "windows-x86_64" } else { "linux-x86_64" };
            let fixtures =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/build").join(profile).join(target).join("fixtures/host");
            let bundle = |name: &str, fixture: &str| {
                let executable = fixtures.join(format!("dokime-rust-{fixture}{}", std::env::consts::EXE_SUFFIX));
                let identity = harmos_runtime::bundle::Identity {
                    name: name.into(),
                    version: "1.0.0".parse().unwrap(),
                    description: String::new(),
                    package: Default::default(),
                };
                bundle::create(&executable, &[], identity, None).unwrap()
            };
            let installation = credentials::tempdir()?;
            let shipped = installation.path().join(installation::PLUGINS);
            fs::create_dir(&shipped)?;
            fs::write(shipped.join("shipped.dokime"), bundle("shipped", "plugin"))?;
            let user = bundle("added", "thermal");
            for allowed in [false, true] {
                let root = credentials::tempdir()?;
                let mut settings = growing_artifacts::settings();
                settings.installation = Some(installation.path().into());
                let policy = Policy {
                    plugin_install: Some(allowed),
                    ..Default::default()
                };
                let mut host = Host::open_store(root.path(), settings, policy)?;
                host.assembly = Some(Arc::new(Box::pin(services::assemble(&host, root.path(), &growing_artifacts::operations())).await?));
                // Drive the watcher's scans directly, without a timer or a competing background scan.
                let mut folders = Folders::default();
                host.scan_plugin_folders(&mut folders, true).await?;
                host.await_plugin_ready("shipped").await?;
                fs::create_dir_all(host.plugins_folder())?;
                fs::write(host.plugins_folder().join("added.dokime"), &user)?;
                let added = host.scan_plugin_folders(&mut folders, false).await?;
                if allowed {
                    assert_eq!(added[0].0, "added");
                    host.await_plugin_ready("added").await?;
                } else {
                    assert!(added.is_empty());
                    assert_eq!(lock(&host.plugin_admission_failures)?.pop().unwrap().1, INSTALL_DISABLED);
                    host.scan_plugin_folders(&mut folders, false).await?;
                    let context = host.plugin_context("Test Plugin Policy")?;
                    assert!(!context.host.plugins().await?.iter().any(|entry| entry.name == "added"));
                    assert_eq!(host.add_managed("added", Path::new("missing"), &[]).await.unwrap_err().to_string(), INSTALL_DISABLED);
                    assert_eq!(host.add_remote("remote", "invalid").await.unwrap_err().to_string(), INSTALL_DISABLED);
                    // A caller-supplied origin cannot claim the installation directory's exemption.
                    let transport = harmos_runtime::grpc::Settings {
                        address: "127.0.0.1:0".parse()?,
                        ..Default::default()
                    };
                    let listener = host.assembly.as_ref().unwrap().runtime.grpc().attach(transport).await?;
                    let endpoint = format!("http://{}", listener.local_addr());
                    let mut client = dokime_protocol::host::plugins_client::PluginsClient::connect(endpoint).await?;
                    let request = dokime_protocol::host::PluginsCreateRequest {
                        origin: Some(INSTALLATION_ORIGIN.into()),
                        bundle: Some(Default::default()),
                        ..Default::default()
                    };
                    let error = client.create(request).await.unwrap_err();
                    assert_eq!(error.code(), tonic::Code::PermissionDenied, "{error}");
                    assert_eq!(error.message(), INSTALL_DISABLED);
                    drop(client);
                    listener.detach().await?;
                }
                assert!(lock(&host.plugin_admission_failures)?.is_empty());
                host.shutdown().await?;
            }
            Ok(())
        }))
    }

    #[test]
    fn a_failed_scan_is_retried_and_shown_only_while_it_repeats() -> std::result::Result<(), Box<dyn std::error::Error>> {
        credentials::run(Box::pin(async {
            let root = credentials::tempdir()?;
            let mut host = Host::open_store(root.path(), growing_artifacts::settings(), Policy::default())?;
            host.assembly = Some(Arc::new(Box::pin(services::assemble(&host, root.path(), &growing_artifacts::operations())).await?));
            let mut folders = Folders::default();
            let file = root.path().join(dokime_storage::settings::FILE);
            let readable = fs::read(&file)?;

            // One Failed Scan Is Retried Without Naming a Fault
            fs::write(&file, "[")?;
            host.scan_or_retry(&mut folders, false).await;
            assert!(lock(&host.plugin_admission_failures)?.is_empty());

            // A Repeated Failure Is Shown Once, and Blames No Bundle
            for _ in 0..2 {
                host.scan_or_retry(&mut folders, false).await;
                let failures = lock(&host.plugin_admission_failures)?.clone();
                assert_eq!(failures.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), [SCAN_FAILURE]);
                assert!(!failures[0].1.contains("Bundle"), "{failures:?}");
            }

            // The Next Good Scan Clears It
            fs::write(&file, readable)?;
            host.scan_or_retry(&mut folders, false).await;
            assert!(lock(&host.plugin_admission_failures)?.is_empty());
            host.shutdown().await?;
            Ok(())
        }))
    }

    #[test]
    fn saved_entries_keep_settings_and_default_to_enabled() {
        let root = tempfile::tempdir().unwrap();
        let settings = dokime_storage::settings::Settings::open(root.path()).unwrap();
        let mut saved = BTreeMap::new();
        saved.insert(
            "plugin_ab".to_owned(),
            Saved {
                bundle: Some("acme.dokime".into()),
                enabled: false,
                ..Default::default()
            },
        );
        settings.save(SAVED, &saved).unwrap();
        assert_eq!(settings.get::<BTreeMap<String, Saved>>(SAVED).unwrap(), Some(saved));
        fs::write(root.path().join(dokime_storage::settings::FILE), "[plugins.plugin_cd]\naddress = \"http://127.0.0.1:1\"\n").unwrap();
        let read = settings.get::<BTreeMap<String, Saved>>(SAVED).unwrap().unwrap();
        assert!(read["plugin_cd"].enabled);
        assert_eq!(file_stem("acme psu/1"), "acme_psu_1");
    }

    #[test]
    fn only_names_earlier_releases_generated_move_to_the_identifier() {
        assert!(generated_entry_name(&hashed_entry_name("example_pack")));
        assert!(generated_entry_name(&format!("plugin_{:032x}", 7u128)));
        for name in ["example_pack", "thermal_copy", "plugin_ab", "plugin_0123456789ABCDEF0123456789abcdef"] {
            assert!(!generated_entry_name(name), "{name}");
        }
    }
}
