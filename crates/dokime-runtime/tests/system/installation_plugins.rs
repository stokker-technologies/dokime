/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Plugins Return From the Installation and Plugins Folders

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    collections::{BTreeMap, HashMap},
    env::consts::{EXE_SUFFIX, OS},
    error::Error,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

// Third Party Imports
use harmos_protocol::host::{PluginEntry, PluginState, PluginValue, plugin_placement};
use harmos_runtime::bundle::Identity;
use sha2::{Digest, Sha256};
use tonic::transport::Endpoint;

// Local Imports
use super::support;
use dokime::MapValue;
use dokime_client_internal::{Client, ExecutionState, ResultStatus};
use dokime_packaging::{
    bundle,
    installer::{self, PackageOptions},
};
use dokime_protocol::host::execution_outcome;
use dokime_runtime::{Host, HostSettings, services};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

fn shipped_bundle(executable: &Path, name: &str, version: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let identity = Identity {
        name: name.into(),
        version: version.parse()?,
        description: String::new(),
        package: Default::default(),
    };
    bundle::create(executable, &[], identity, None).map_err(|error| error as Box<dyn Error>)
}

async fn open(root: &Path, installation: &Path) -> Result<(services::Server, Client), Box<dyn Error>> {
    let host = HostSettings {
        installation: Some(installation.to_path_buf()),
        ..support::settings()
    };
    let server = services::serve("127.0.0.1:0".parse()?, root, host, support::service_settings()).await?;
    let channel = Endpoint::from_shared(format!("http://{}", server.endpoint()))?.connect().await?;
    let client = Client::from_channel(channel, support::client_settings())?;
    Ok((server, client))
}

/// The Settled Entries by Name.
async fn inventory(client: &Client) -> Result<BTreeMap<String, PluginEntry>, Box<dyn Error>> {
    let mut entries = BTreeMap::new();
    for entry in client.plugins.list().await?.entries {
        let state = if entry.value.as_ref().unwrap().enabled { PluginState::Ready } else { PluginState::Stopped };
        let entry = support::plugin_state(&client.plugins, entry, state).await?;
        entries.insert(entry.name.clone(), entry);
    }
    Ok(entries)
}

fn digest(entry: &PluginEntry) -> &[u8] {
    let Some(plugin_placement::Kind::Managed(managed)) = entry.placement.as_ref().unwrap().kind.as_ref() else {
        panic!("Managed Entry Required")
    };
    &managed.sha256
}

/// The Bundle Files in the Host Root's Plugins Folder.
fn kept(root: &Path) -> Result<Vec<String>, Box<dyn Error>> {
    let mut files = fs::read_dir(root.join(dokime_runtime::layout::PLUGINS))?
        .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
        .collect::<Result<Vec<_>, Box<dyn Error>>>()?;
    files.retain(|name| name.ends_with(".dokime"));
    files.sort();
    Ok(files)
}

async fn install_user(client: &Client, bytes: Vec<u8>, identity: &str, enabled: bool) -> Result<PluginEntry, Box<dyn Error>> {
    let (placement, options) = support::bundles::installation(client, bytes).await?;
    let entry = client.plugins.create_with(identity.to_owned(), placement, PluginValue { enabled }, options).await?;
    let state = if enabled { PluginState::Ready } else { PluginState::Stopped };
    support::plugin_state(&client.plugins, entry, state).await
}

/// Wait Until the Live Entries Satisfy the Condition, as the Host Scans Its Plugins Folder.
async fn until(
    client: &Client, mut done: impl FnMut(&BTreeMap<String, PluginEntry>) -> bool,
) -> Result<BTreeMap<String, PluginEntry>, Box<dyn Error>> {
    loop {
        let entries = inventory(client).await?;
        if done(&entries) {
            return Ok(entries);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/* === Tests === */

#[test]
fn plugins_return_from_their_folders_across_restarts() -> Result<(), Box<dyn Error>> {
    support::run(Box::pin(async {
        tokio::time::timeout(support::SYSTEM_HANG_GUARD, async {
            // Install Two Shipped Bundles at Startup Under the Names Their Identities Run As.
            let root = support::tempdir()?;
            let installation = tempfile::tempdir()?;
            let plugins = installation.path().join("plugins");
            fs::create_dir_all(&plugins)?;
            let executable = support::thermal_fixture()?;
            let mut first_path = plugins.join("first.dokime");
            fs::write(&first_path, shipped_bundle(&executable, "example_testhub", "1.0.0")?)?;
            fs::write(plugins.join("second.dokime"), shipped_bundle(&support::ping_fixture()?, "example_pack", "1.0.0")?)?;
            let (server, client) = open(root.path(), installation.path()).await?;
            let first = inventory(&client).await?;
            assert_eq!(first.keys().cloned().collect::<Vec<_>>(), {
                let mut names = vec!["example_testhub".to_owned(), "example_pack".to_owned()];
                names.sort();
                names
            });
            for entry in first.values() {
                assert_eq!(entry.origin, "installation");
            }

            // A Disabled User Install Is Kept in the Host Root's Plugins Folder and Settings.
            let user = install_user(
                &client,
                shipped_bundle(&support::secrets_fixture()?, "example_pack_user", "1.0.0")?,
                "example_pack_user",
                false,
            )
            .await?;
            assert_eq!(kept(root.path())?, ["example_pack_user.dokime"]);
            let settings = fs::read_to_string(root.path().join(dokime_runtime::layout::SETTINGS))?;
            assert!(settings.contains(&user.name) && settings.contains("enabled = false"), "{settings}");
            server.close().await?;

            // Restart Returns Every Plugin With Its Bundle and Enablement.
            let (server, client) = open(root.path(), installation.path()).await?;
            let restarted = inventory(&client).await?;
            assert_eq!(restarted.len(), 3);
            for (name, entry) in &first {
                assert_eq!(digest(&restarted[name]), digest(entry));
            }
            assert_eq!(digest(&restarted[&user.name]), digest(&user));
            assert!(!restarted[&user.name].value.as_ref().unwrap().enabled);
            server.close().await?;

            // A Renamed Shipped Bundle Keeps Its Entry Name.
            let renamed = plugins.join("renamed.dokime");
            fs::rename(&first_path, &renamed)?;
            first_path = renamed;
            let (server, client) = open(root.path(), installation.path()).await?;
            let renamed = inventory(&client).await?;
            let testhub = "example_testhub".to_owned();
            assert_eq!(renamed.len(), 3);
            assert_eq!(renamed[&testhub].description.as_ref().unwrap().version, "1.0.0");
            server.close().await?;

            // Changed Content Updates Its Entry and a Removed Shipped Bundle Removes Its Entry.
            fs::write(&first_path, shipped_bundle(&executable, "example_testhub", "2.0.0")?)?;
            fs::remove_file(plugins.join("second.dokime"))?;
            let (server, client) = open(root.path(), installation.path()).await?;
            let updated = inventory(&client).await?;
            assert_eq!(updated.len(), 2);
            assert_eq!(updated[&testhub].description.as_ref().unwrap().version, "2.0.0");
            assert_eq!(digest(&updated[&user.name]), digest(&user));
            server.close().await?;

            // Removing the Installation Folder Leaves Only the User's Plugins.
            fs::remove_file(&first_path)?;
            fs::remove_dir(&plugins)?;
            let (server, client) = open(root.path(), installation.path()).await?;
            let remaining = inventory(&client).await?;
            assert_eq!(remaining.keys().collect::<Vec<_>>(), [&user.name]);
            server.close().await?;
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}

#[test]
fn bundles_added_to_or_removed_from_the_plugins_folder_install_and_uninstall() -> Result<(), Box<dyn Error>> {
    support::run(Box::pin(async {
        tokio::time::timeout(support::SYSTEM_HANG_GUARD, async {
            // A Running Host Installs a Bundle Dropped Into Its Plugins Folder.
            let root = support::tempdir()?;
            let installation = tempfile::tempdir()?;
            let (server, client) = open(root.path(), installation.path()).await?;
            assert!(inventory(&client).await?.is_empty());
            let folder = root.path().join(dokime_runtime::layout::PLUGINS);
            fs::create_dir_all(&folder)?;
            let dropped = folder.join("dropped.dokime");
            fs::write(&dropped, shipped_bundle(&support::thermal_fixture()?, "example_pack", "1.0.0")?)?;
            let name = "example_pack".to_owned();
            let installed =
                until(&client, |entries| entries.get(&name).is_some_and(|entry| entry.state == PluginState::Ready as i32)).await?;
            assert!(installed[&name].origin.is_empty());

            // Turning It Off Is Kept, So It Returns Off.
            let entry = installed[&name].clone();
            client.plugins.set(name.clone(), PluginValue { enabled: false }, entry.revision).await?;
            server.close().await?;
            let (server, client) = open(root.path(), installation.path()).await?;
            assert!(!inventory(&client).await?[&name].value.as_ref().unwrap().enabled);

            // Deleting the File Uninstalls the Plugin.
            fs::remove_file(&dropped)?;
            until(&client, |entries| !entries.contains_key(&name)).await?;

            // Uninstalling Through the Client Deletes the Kept Bundle.
            let user =
                install_user(&client, shipped_bundle(&support::thermal_fixture()?, "example_pack", "1.0.0")?, "example_pack", true).await?;
            assert_eq!(kept(root.path())?, ["example_pack.dokime"]);
            client.plugins.delete(user.name.clone(), user.revision).await?;
            assert!(kept(root.path())?.is_empty());
            server.close().await?;
            let (server, client) = open(root.path(), installation.path()).await?;
            assert!(inventory(&client).await?.is_empty());
            server.close().await?;
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}

#[test]
fn plugins_saved_under_hashed_entry_names_return_under_their_identity() -> Result<(), Box<dyn Error>> {
    support::run(Box::pin(async {
        tokio::time::timeout(support::SYSTEM_HANG_GUARD, async {
            // Earlier Releases Named Entries by a Hash of the Identity; the Saved Choice Follows the Bundle.
            let root = support::tempdir()?;
            let installation = tempfile::tempdir()?;
            open(root.path(), installation.path()).await?.0.close().await?;
            let folder = root.path().join(dokime_runtime::layout::PLUGINS);
            fs::create_dir_all(&folder)?;
            fs::write(folder.join("example_pack.dokime"), shipped_bundle(&support::thermal_fixture()?, "example_pack", "1.0.0")?)?;
            let hashed = Sha256::digest(b"example_pack")[..16].iter().map(|byte| format!("{byte:02x}")).collect::<String>();
            let settings = root.path().join(dokime_runtime::layout::SETTINGS);
            let earlier = fs::read_to_string(&settings).unwrap_or_default();
            fs::write(&settings, format!("{earlier}\n[plugins.plugin_{hashed}]\nbundle = \"example_pack.dokime\"\nenabled = false\n"))?;
            let (server, client) = open(root.path(), installation.path()).await?;
            let entries = inventory(&client).await?;
            assert_eq!(entries.keys().collect::<Vec<_>>(), ["example_pack"]);
            assert!(!entries["example_pack"].value.as_ref().unwrap().enabled);
            let kept = fs::read_to_string(&settings)?;
            assert!(kept.contains("[plugins.example_pack]") && !kept.contains(&hashed), "{kept}");
            server.close().await?;
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}

#[test]
fn corrupt_bundles_report_health_and_keep_valid_bundles() -> Result<(), Box<dyn Error>> {
    support::run(Box::pin(async {
        tokio::time::timeout(support::SYSTEM_HANG_GUARD, async {
            // Put a Corrupt Bundle Before a Valid Bundle in Enumeration Order.
            let root = support::tempdir()?;
            let installation = tempfile::tempdir()?;
            let plugins = installation.path().join("plugins");
            fs::create_dir_all(&plugins)?;
            let corrupt = plugins.join("a-corrupt.dokime");
            fs::write(&corrupt, b"corrupt archive")?;
            fs::write(plugins.join("z-valid.dokime"), shipped_bundle(&support::thermal_fixture()?, "example_pack", "1.0.0")?)?;
            let (server, client) = open(root.path(), installation.path()).await?;
            assert!(client.status.get().await?.status.unwrap().available);
            assert_eq!(inventory(&client).await?.len(), 1);
            let health = client.evidence.health_events.list(Default::default()).await?;
            assert_eq!(health.events.len(), 1);
            assert!(health.events[0].message.contains(&corrupt.display().to_string()));
            server.close().await?;
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}

#[test]
fn a_user_install_wins_over_the_shipped_bundle_of_the_same_plugin() -> Result<(), Box<dyn Error>> {
    support::run(Box::pin(async {
        tokio::time::timeout(support::SYSTEM_HANG_GUARD, async {
            // Install the Plugin as a User.
            let root = support::tempdir()?;
            let installation = tempfile::tempdir()?;
            let executable = support::thermal_fixture()?;
            let (server, client) = open(root.path(), installation.path()).await?;
            let user = install_user(&client, shipped_bundle(&executable, "example_pack", "1.0.0")?, "example_pack", true).await?;
            server.close().await?;

            // A Shipped Bundle of the Same Plugin Does Not Replace the User's.
            let plugins = installation.path().join("plugins");
            fs::create_dir_all(&plugins)?;
            fs::write(plugins.join("example_pack.dokime"), shipped_bundle(&executable, "example_pack", "2.0.0")?)?;
            let (server, client) = open(root.path(), installation.path()).await?;
            let current = inventory(&client).await?;
            assert_eq!(current.len(), 1);
            assert_eq!(digest(&current[&user.name]), digest(&user));
            assert!(current[&user.name].origin.is_empty());
            server.close().await?;
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}

#[test]
fn prepared_installer_layout_lists_and_runs_its_shipped_template() -> Result<(), Box<dyn Error>> {
    support::run(Box::pin(async {
        tokio::time::timeout(support::SYSTEM_HANG_GUARD, async {
            // Fabricate the Distribution Inventory and Its Selected Plugin Through the Bundle API.
            let source = tempfile::tempdir()?;
            let installation = tempfile::tempdir()?;
            let root = support::tempdir()?;
            let executable = support::thermal_fixture()?;
            fs::create_dir_all(source.path().join("bin"))?;
            fs::create_dir_all(source.path().join("organization"))?;
            let mut files = BTreeMap::new();
            let product = fs::read(&executable)?;
            for name in [format!("bin/dokime{EXE_SUFFIX}"), format!("bin/dokime-gui{EXE_SUFFIX}")] {
                fs::write(source.path().join(&name), &product)?;
                files.insert(name, product.clone());
            }
            for name in ["LICENSE", "NOTICE", "THIRD-PARTY-NOTICES"] {
                fs::write(source.path().join(name), b"example terms")?;
                files.insert(name.into(), b"example terms".to_vec());
            }
            let organization = b"[app]\nlabel='Example Test Hub'\n[app.artwork]\napplication='icon.png'\ninstaller='icon.png'\n";
            let icon = include_bytes!("icon.png");
            fs::write(source.path().join("organization/organization.toml"), organization)?;
            fs::write(source.path().join("organization/icon.png"), icon)?;
            files.insert("organization/organization.toml".into(), organization.to_vec());
            files.insert("organization/icon.png".into(), icon.to_vec());
            let files: BTreeMap<_, _> = files.into_iter().map(|(name, bytes)| (name, harmos_runtime::bundle::digest(&bytes))).collect();
            let metadata =
                serde_json::json!({"schema":1,"version":env!("CARGO_PKG_VERSION"),"target":bundle::native_target(),"source_revision":"f7c50e68","channel":"nightly","plugins":[],"files":files});
            fs::write(source.path().join("distribution.json"), serde_json::to_vec(&metadata)?)?;
            let plugin = source.path().join("example_pack.dokime");
            fs::write(&plugin, shipped_bundle(&executable, "example_pack", "1.0.0")?)?;
            let format = match OS {
                "windows" => "nsis",
                "macos" => "dmg",
                _ => "deb",
            };
            let manifest = source.path().join("installer.toml");
            fs::write(
                &manifest,
                format!(
                    "[installer]\nversion='1.2.3'\nidentifier='com.example.testhub'\nformats=['{format}']\n[dokime]\nversion='{}'\n",
                    env!("CARGO_PKG_VERSION")
                ),
            )?;

            // Prepare the Exact Native Payload Without Running an Installer Tool.
            let options = PackageOptions {
                command: |_| panic!("Native Installer Tools Must Not Run in This Story"),
                artifacts: Some(source.path().to_path_buf()),
                plugins: vec![plugin],
                output: PathBuf::new(),
                sign: false,
                formats: Vec::new(),
                target: None,
            };
            let prepared = installer::prepare(&manifest, &options, &mut installer::Observer::default()).await?;
            let (directory, executables) = if cfg!(target_os = "linux") {
                for (destination, source) in &prepared.settings().deb().files {
                    let destination = installation.path().join(destination.strip_prefix("/")?);
                    fs::create_dir_all(destination.parent().unwrap())?;
                    fs::copy(source, destination)?;
                }
                let directory = installation.path().join("usr/lib/com-example-testhub");
                (directory.clone(), directory)
            } else {
                let (directory, executables) = if cfg!(target_os = "macos") {
                    let contents = installation.path().join("Lunar.app/Contents");
                    (contents.join("Resources"), contents.join("MacOS"))
                } else {
                    (installation.path().to_path_buf(), installation.path().to_path_buf())
                };
                fs::create_dir_all(&executables)?;
                prepared.settings().copy_resources(&directory)?;
                for name in [format!("dokime{EXE_SUFFIX}"), format!("dokime-gui{EXE_SUFFIX}")] {
                    fs::copy(prepared.settings().project_out_directory().join(&name), executables.join(name))?;
                }
                (directory, executables)
            };
            assert!(directory.join("plugins/example_pack.dokime").is_file());

            // List the Shipped Entry and Run Its Template Through the Host Client.
            let product = executables.join(format!("dokime{EXE_SUFFIX}"));
            assert!(product.is_file());
            let directory = dokime_packaging::installation::directory(&product)?;
            let (server, client) = open(root.path(), &directory).await?;
            assert_eq!(inventory(&client).await?.len(), 1);
            let suite = client.suites.list().await?.values.remove(0);
            let suite_id = suite.metadata.as_ref().unwrap().identifier.clone();
            let template = suite.templates[0].metadata.as_ref().unwrap().identifier.clone();
            let cases = support::materialize(&client, suite_id, &template, HashMap::new()).await?;
            let execution = support::admit(&client, cases).await?.remove(0);
            let mut progress = client.executions.progress.watch(execution.clone()).await?;
            let mut sealed = false;
            while let Some(frame) = progress.next().await? {
                if frame.phase == "prompt" {
                    let pending = client.prompts.list(execution.clone(), true).await?;
                    let prompt = pending.prompts[0].prompt.as_ref().unwrap().prompt_id.clone();
                    client.prompts.answers.create(prompt, "Yes", MapValue::default(), true).await?;
                }
                sealed |= frame.sealed;
            }
            assert!(sealed);
            let detail = client.executions.get(execution).await?.execution.unwrap();
            assert_eq!(detail.summary.unwrap().state, ExecutionState::Sealed as i32);
            let Some(execution_outcome::Attribution::Evaluated(outcome)) = detail.outcome.and_then(|outcome| outcome.attribution) else {
                panic!("Template Must Finish With an Evaluated Outcome")
            };
            assert_eq!(outcome.status, ResultStatus::Passed as i32);
            server.close().await?;
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}

#[test]
fn failed_admission_does_not_block_other_installation_plugins() -> Result<(), Box<dyn Error>> {
    support::run(Box::pin(async {
        tokio::time::timeout(support::SYSTEM_HANG_GUARD, async {
            // A Verified Bundle Can Still Fail Native Process Admission.
            let root = support::tempdir()?;
            let installation = tempfile::tempdir()?;
            let plugins = installation.path().join("plugins");
            fs::create_dir_all(&plugins)?;
            let invalid = installation.path().join(format!("example_pack{EXE_SUFFIX}"));
            fs::write(&invalid, b"invalid native executable")?;
            let failed = plugins.join("a-failed.dokime");
            fs::write(&failed, shipped_bundle(&invalid, "example_testhub", "1.0.0")?)?;
            fs::write(plugins.join("z-valid.dokime"), shipped_bundle(&support::thermal_fixture()?, "example_pack", "1.0.0")?)?;
            // The Host Serves With Both Entries Installed While They Start; Each Then Settles on Its Own.
            let (server, client) = open(root.path(), installation.path()).await?;
            assert!(client.status.get().await?.status.unwrap().available);
            assert_eq!(client.plugins.list().await?.entries.len(), 2);
            let entries = loop {
                let entries = client.plugins.list().await?.entries;
                let settled = entries.iter().all(|entry| entry.state != PluginState::Connecting as i32);
                let health = client.evidence.health_events.list(Default::default()).await?.events;
                if settled && health.iter().any(|event| event.message.contains(&failed.display().to_string())) {
                    break entries;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            };
            let named = |identity: &str| entries.iter().find(|entry| entry.name == identity).unwrap();
            assert_eq!(named("example_pack").state, PluginState::Ready as i32);
            let unavailable = named("example_testhub");
            assert_eq!(unavailable.state, PluginState::Unavailable as i32);
            assert!(unavailable.failure.is_some());
            server.close().await?;
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}

#[test]
fn host_startup_future_can_cross_threads() {
    fn require_send(_: impl Send) {}
    fn check(root: &Path) {
        let startup = Host::open(root, support::settings(), support::service_settings());
        require_send(startup);
    }
    check(Path::new("."));
}
