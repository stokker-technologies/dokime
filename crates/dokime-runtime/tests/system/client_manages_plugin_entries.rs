/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Client Manages Plugin Entries

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::error::Error;
use std::num::NonZeroUsize;

// Third Party Imports
use tokio::sync::mpsc;
use tokio::time::timeout;
use tonic::transport::Endpoint;

// Local Imports
use super::client_runs_thermal_suite_over_grpc::HostProcess;
use super::support;
use dokime::client;
use dokime::plugin::Lifecycle;
use dokime::{ConnectionSettings, Plugin};
use dokime_client_internal::Client;
use dokime_client_internal::{PluginsCreateOptions, PluginsListOptions, PluginsSettingsListOptions, PluginsWatchOptions};
use dokime_runtime::{PluginProcess, describe_plugin, services};
use harmos_protocol::host::{PluginPlacement, PluginRemote, PluginState, PluginValue};
use harmos_protocol::host::{plugin_placement, plugins_watch_response};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/// A Registration Built Against This Host's Own SDK Version.
fn registration() -> PluginsCreateOptions {
    PluginsCreateOptions {
        sdk_version: Some(env!("CARGO_PKG_VERSION").into()),
        ..Default::default()
    }
}

/// A Plugin That Stores a Value Through Its Library State Handle on Its First Initialization and Reports What It Read.
fn stateful_fixture(observations: mpsc::UnboundedSender<String>) -> Plugin {
    let initialize = Lifecycle::new(async move |context| {
        // Read Through the Library Handle and Persist Before Initialization Completes.
        let state = context.state()?;
        let value = state.get::<String>().await?;
        if value.is_empty() {
            let stale = context.state()?;
            assert_eq!(state.put(&String::from("durable value")).await?, 1);
            let error = stale.put(&String::from("stale value")).await.unwrap_err();
            assert!(format!("{error:?}").contains("state_revision_conflict"), "{error:?}");
        }
        observations.send(value).map_err(|_| dokime::Error::Invalid("Observe Plugin State: Keep the Story Receiver Open".into()))?;
        Ok(())
    });
    Plugin {
        id: "fixture".into(),
        initialize: Some(initialize),
        ..Plugin::of::<()>("1.0.0")
    }
}

/* === Tests === */

#[test]
fn client_manages_plugin_entries() -> Result<(), Box<dyn Error>> {
    support::run(Box::pin(async {
        timeout(support::SYSTEM_HANG_GUARD, async {
            // Create a Remote Entry Through Product Policy
            eprintln!("Plugin Registration: Create a Remote Entry Through Product Policy");
            let root = support::tempdir()?;
            let credential_root = support::tempdir()?;
            let credentials = support::CredentialStore::start(credential_root.path()).await?;
            let mut plugin = PluginProcess::start(&support::thermal_fixture()?, true, &support::settings().placement).await?;
            let process = HostProcess::start_with_environment(root.path(), &credentials.environment).await?;
            let channel = Endpoint::from_shared(process.url.clone())?.connect().await?;
            let client = Client::from_channel(channel, support::client_settings())?;
            let placement = PluginPlacement {
                kind: Some(plugin_placement::Kind::Remote(PluginRemote { url: plugin.endpoint().into() })),
            };
            let enabled = PluginValue { enabled: true };
            let entry = client.plugins.create_with("thermal", placement.clone(), enabled, registration()).await?.entry.unwrap();
            let entry = support::plugin_state(&client.plugins, entry, PluginState::Ready).await?;
            assert_eq!(entry.name, "thermal");
            assert_eq!(entry.state, PluginState::Ready as i32);
            assert_eq!(entry.placement, Some(placement.clone()));
            let admitted = client.plugins.list().await?;
            assert_eq!(admitted.entries, vec![entry.clone()]);
            let invalid = PluginPlacement {
                kind: Some(plugin_placement::Kind::Remote(PluginRemote { url: "not a URL".into() })),
            };
            assert!(client.plugins.create_with("invalid", invalid, enabled, registration()).await.is_err());

            // Refuse a Registration Built Against an SDK This Host Cannot Serve
            eprintln!("Plugin Registration: Refuse a Registration Built Against an SDK This Host Cannot Serve");
            let newer = PluginsCreateOptions {
                sdk_version: Some("999.0.0".into()),
                ..Default::default()
            };
            assert!(client.plugins.create_with("newer", placement.clone(), enabled, newer).await.is_err());
            assert_eq!(client.plugins.list().await?.entries, vec![entry.clone()]);
            eprintln!("Plugin Registration: Close Host");
            process.close().await?;

            // A Registration Ends With the Host; the Plugin Registers Again, and Old Read Cuts Are Fenced
            eprintln!("Plugin Registration: A Registration Ends With the Host; Register Again and Fence Old Read Cuts");
            let process = HostProcess::start_with_environment(root.path(), &credentials.environment).await?;
            let channel = Endpoint::from_shared(process.url.clone())?.connect().await?;
            let client = Client::from_channel(channel, support::client_settings())?;
            assert!(client.plugins.list().await?.entries.is_empty(), "a plugin that registered itself is not kept");
            let saved = client.plugins.create_with("thermal", placement.clone(), enabled, registration()).await?.entry.unwrap();
            assert_eq!(saved.name, entry.name);
            assert_eq!(saved.placement, entry.placement);
            let restarted = client.plugins.restart(saved.name.clone(), saved.revision.clone()).await?;
            eprintln!("Plugin Registration: Await Restarted Entry Ready");
            let restarted = support::plugin_state(&client.plugins, restarted, PluginState::Ready).await?;
            assert_eq!(restarted.state, PluginState::Ready as i32);
            let options = PluginsListOptions {
                at: admitted.resolved_at,
                ..Default::default()
            };
            assert!(client.plugins.list_with(options).await.is_err());

            // Deletion Leaves the User-Owned Remote Process Available for Reattachment
            eprintln!("Plugin Registration: Deletion Leaves the User-Owned Remote Process Available for Reattachment");
            client.plugins.delete(restarted.name, restarted.revision).await?;
            assert!(client.plugins.list().await?.entries.is_empty());
            let readded = client.plugins.create_with("thermal", placement, enabled, registration()).await?.entry.unwrap();
            let readded = support::plugin_state(&client.plugins, readded, PluginState::Ready).await?;
            assert_eq!(readded.name, entry.name);
            assert_eq!(readded.state, PluginState::Ready as i32);
            let suites = client.suites.list(String::new()).await?.values;
            assert!(!suites.is_empty() && suites.iter().all(|suite| !suite.unavailable));

            // A Stopped Plugin Stays Listed as Offline With Its Last Description and Unavailable Suites
            eprintln!("Plugin Registration: A Stopped Plugin Stays Listed as Offline With Its Last Description and Unavailable Suites");
            plugin.close().await?;
            let offline = client.plugins.get("thermal").await?.entry.unwrap();
            let offline = support::plugin_state(&client.plugins, offline, PluginState::Offline).await?;
            assert_eq!(offline.failure, None);
            assert_eq!(offline.description, readded.description);
            let retained = client.suites.list(String::new()).await?.values;
            assert_eq!(
                retained.iter().map(|suite| &suite.metadata).collect::<Vec<_>>(),
                suites.iter().map(|suite| &suite.metadata).collect::<Vec<_>>()
            );
            assert!(retained.iter().all(|suite| suite.unavailable));
            eprintln!("Plugin Registration: Close Host");
            process.close().await?;

            // A Registration Is Not Reconnected After a Host Restart
            eprintln!("Plugin Registration: A Registration Is Not Reconnected After a Host Restart");
            let process = HostProcess::start_with_environment(root.path(), &credentials.environment).await?;
            let channel = Endpoint::from_shared(process.url.clone())?.connect().await?;
            let client = Client::from_channel(channel, support::client_settings())?;
            assert!(client.plugins.list().await?.entries.is_empty());

            // Starting the Plugin Again Registers It at Its New Address and Brings It Back Online
            eprintln!("Plugin Registration: Starting the Plugin Again Registers It at Its New Address and Brings It Back Online");
            let mut plugin = PluginProcess::start(&support::thermal_fixture()?, true, &support::settings().placement).await?;
            let moved = PluginPlacement {
                kind: Some(plugin_placement::Kind::Remote(PluginRemote { url: plugin.endpoint().into() })),
            };
            let again = client.plugins.create_with("thermal", moved.clone(), enabled, registration()).await?.entry.unwrap();
            let again = support::plugin_state(&client.plugins, again, PluginState::Ready).await?;
            assert_eq!(again.placement, Some(moved));
            let listed = client.plugins.list().await?.entries;
            assert_eq!(listed.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), ["thermal"]);
            assert!(client.suites.list(String::new()).await?.values.iter().all(|suite| !suite.unavailable));
            plugin.close().await?;
            let offline = support::plugin_state(&client.plugins, again, PluginState::Offline).await?;
            client.plugins.delete(offline.name, offline.revision).await?;
            eprintln!("Plugin Registration: Close Host");
            process.close().await?;
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}

#[test]
fn product_plugin_policy_preserves_origin_cuts_and_replay() -> Result<(), Box<dyn Error>> {
    support::run(Box::pin(async {
        // Create a Disabled Entry Without Owning a Remote Process.
        let root = support::tempdir()?;
        let server = services::serve("127.0.0.1:0".parse()?, root.path(), support::settings(), support::service_settings()).await?;
        let channel = Endpoint::from_shared(format!("http://{}", server.endpoint()))?.connect().await?;
        let client = Client::from_channel(channel, support::client_settings())?;
        let placement = PluginPlacement {
            kind: Some(plugin_placement::Kind::Remote(PluginRemote { url: "http://127.0.0.1:1".into() })),
        };
        let options = PluginsCreateOptions {
            origin: Some("fixture".into()),
            request_id: Some("origin-round-trip".into()),
            ..registration()
        };
        let created = client.plugins.create_with("fixture", placement.clone(), PluginValue { enabled: false }, options.clone()).await?;
        let entry = created.entry.as_ref().unwrap();
        assert_eq!(entry.origin, "fixture");
        assert_eq!(entry.placement, Some(placement.clone()));
        assert_eq!(client.plugins.get("fixture").await?.entry.as_ref(), Some(entry));
        let listed = client.plugins.list().await?;
        assert_eq!(listed.entries, vec![entry.clone()]);
        let replayed = client.plugins.create_with("fixture", placement.clone(), PluginValue { enabled: false }, options.clone()).await?;
        assert_eq!(replayed, created);
        let conflict = PluginsCreateOptions {
            origin: Some("changed".into()),
            ..options
        };
        assert!(client.plugins.create_with("fixture", placement, PluginValue { enabled: false }, conflict).await.is_err());

        // The Product Watch Returns the Same Entry and Retained Read Boundary.
        let mut watch = client
            .plugins
            .watch_with(PluginsWatchOptions {
                name: Some("fixture".into()),
                at: listed.resolved_at.clone(),
                ..Default::default()
            })
            .await?;
        let opening = watch.next().await?.ok_or("Watch Plugin: Return Its Opening Snapshot")?;
        let Some(plugins_watch_response::Event::Snapshot(snapshot)) = opening.event else {
            return Err("Watch Plugin: Return Its Opening Snapshot".into());
        };
        assert_eq!(snapshot.entries, vec![entry.clone()]);
        assert_eq!(opening.resolved_at, listed.resolved_at);
        drop(watch);

        // Settings Admission and Conditional Mutations Share the Native Policy Owner.
        assert!(client.plugins.settings.list_with("fixture", PluginsSettingsListOptions::default()).await.is_err());
        assert!(client.plugins.delete("fixture", vec![0]).await.is_err());
        let updated = client.plugins.set("fixture", PluginValue { enabled: false }, entry.revision.clone()).await?.entry.unwrap();
        assert_eq!(updated.origin, entry.origin);
        client.plugins.delete("fixture", updated.revision).await?;
        assert!(client.plugins.list().await?.entries.is_empty());
        server.close().await?;
        Ok(())
    }))
}

#[test]
fn externally_owned_listener_survives_disable_and_remove() -> Result<(), Box<dyn Error>> {
    support::run(Box::pin(async {
        timeout(support::SYSTEM_HANG_GUARD, async {
            // The SDK Client Owns This Listener Independently of Registry Attachment.
            let root = support::tempdir()?;
            let server = services::serve("127.0.0.1:0".parse()?, root.path(), support::settings(), support::service_settings()).await?;
            let address = format!("http://{}", server.endpoint());
            let owner = client::connect_with(ConnectionSettings {
                target: Some(address.clone()),
                ..Default::default()
            })
            .await?;
            let registered = owner
                .plugins()
                .register(Plugin {
                    id: "fixture".into(),
                    ..Plugin::of::<()>("1.0.0")
                })
                .await?;
            let client = Client::from_channel(Endpoint::from_shared(address)?.connect().await?, support::client_settings())?;
            let entry = client.plugins.get(registered.identifier()).await?.entry.unwrap();
            let placement = entry.placement.clone().unwrap();
            let Some(plugin_placement::Kind::Remote(remote)) = placement.kind.as_ref() else {
                return Err("Read Plugin Placement: Register a Remote Listener".into());
            };

            // Disabling Detaches the Registry and Leaves the Externally Owned Listener Serving.
            let disabled = client.plugins.set("fixture", PluginValue { enabled: false }, entry.revision).await?.entry.unwrap();
            assert_eq!(disabled.state, PluginState::Stopped as i32);
            describe_plugin(&remote.url, &support::settings().placement).await?;
            let enabled = client.plugins.set("fixture", PluginValue { enabled: true }, disabled.revision).await?.entry.unwrap();
            let ready = support::plugin_state(&client.plugins, enabled, PluginState::Ready).await?;

            // Removing Also Leaves That Same Listener Available for Reattachment.
            client.plugins.delete("fixture", ready.revision).await?;
            describe_plugin(&remote.url, &support::settings().placement).await?;
            let created =
                client.plugins.create_with("fixture", placement, PluginValue { enabled: true }, registration()).await?.entry.unwrap();
            support::plugin_state(&client.plugins, created, PluginState::Ready).await?;
            server.close().await?;
            owner.close().await?;
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}

#[test]
fn plugin_state_survives_product_host_restart_and_refuses_stale_revisions() -> Result<(), Box<dyn Error>> {
    support::run(Box::pin(async {
        timeout(support::SYSTEM_HANG_GUARD, async {
            let root = support::tempdir()?;
            let mut settings = support::settings();
            settings.storage.flush_rows = NonZeroUsize::new(1).unwrap();
            // Start the Existing In-Process Product Host and One Externally Owned Listener.
            let server = services::serve("127.0.0.1:0".parse()?, root.path(), settings.clone(), support::service_settings()).await?;
            let client = client::connect_with(ConnectionSettings {
                target: Some(format!("http://{}", server.endpoint())),
                ..Default::default()
            })
            .await?;
            let (observations, mut observed) = mpsc::unbounded_channel();
            let plugin = stateful_fixture(observations.clone());
            let registered = client.plugins().register(plugin).await?;
            assert_eq!(registered.identifier(), "fixture");
            assert_eq!(observed.recv().await.ok_or("Observe Plugin State: Return the Initialization Value")?, "");

            // Restart the Host on the Same Root; the Plugin Registers Again and Reads What It Stored.
            server.close().await?;
            client.close().await?;
            let server = services::serve("127.0.0.1:0".parse()?, root.path(), settings, support::service_settings()).await?;
            let client = client::connect_with(ConnectionSettings {
                target: Some(format!("http://{}", server.endpoint())),
                ..Default::default()
            })
            .await?;
            client.plugins().register(stateful_fixture(observations)).await?;
            assert_eq!(observed.recv().await.ok_or("Observe Plugin State: Return the Reopened Value")?, "durable value");
            client.close().await?;
            server.close().await?;
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}
