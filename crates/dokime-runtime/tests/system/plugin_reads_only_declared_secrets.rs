/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Plugin Reads Only Declared Secrets

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;
use std::error;

// Third Party Imports
use dokime_protocol::host::plugin_placement;
use prost::Message;
use tokio::time;
use tonic::transport::Endpoint;

// Local Imports
use dokime::Metadata;
use dokime::RecordScope;
use dokime::SecretWritable;
use dokime::Value;
use dokime::record_scope;
use dokime_client_internal::Client;
use dokime_client_internal::EvidenceRecordsListOptions;
use dokime_client_internal::PluginsSecretsListOptions;
use dokime_client_internal::SecretsDeleteOptions;
use dokime_client_internal::SecretsSetOptions;
use dokime_client_internal::host::PluginPlacement;
use dokime_client_internal::host::PluginRemote;
use dokime_client_internal::host::PluginState;
use dokime_client_internal::host::PluginValue;
use dokime_protocol::model::value;
use dokime_runtime::PluginProcess;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(PartialEq, Message)]
struct ReadResult {
    #[prost(string, tag = "1")]
    value: String,

    #[prost(string, tag = "2")]
    refusal: String,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

async fn read(client: &Client, plugin: &str, identifier: &str) -> Result<ReadResult, Box<dyn error::Error>> {
    // Materialize the Requested Identifier and Execute the Plugin's Read
    let parameters = HashMap::from([(
        "identifier".into(),
        vec![Value {
            kind: Some(value::Kind::Text(identifier.into())),
        }],
    )]);
    let cases = super::support::materialize(client, format!("{plugin}.secrets"), format!("{plugin}.secrets.read"), parameters).await?;
    let cycle = super::support::admit(client, cases).await?;
    let mut progress = client.executions.progress.watch(cycle[0].clone()).await?;
    while let Some(frame) = progress.next().await? {
        if frame.sealed {
            break;
        }
    }

    // Read the Result Returned Through the Real Invocation Carrier
    let records = client
        .evidence
        .records
        .list_with(
            String::new(),
            EvidenceRecordsListOptions {
                scope: Some(RecordScope {
                    kind: Some(record_scope::Kind::Execution(cycle[0].clone())),
                }),
                versions: Some(Vec::new()),
                between: Some(Default::default()),
                step: Some(String::new()),
                selection: Some(Default::default()),
                ..Default::default()
            },
        )
        .await?;
    assert_eq!(records.records.len(), 1);
    Ok(ReadResult::decode(records.records[0].payload.as_slice())?)
}

/* === Tests === */

#[test]
fn plugin_secret_requirements_follow_secret_storage() -> Result<(), Box<dyn error::Error>> {
    super::support::run(Box::pin(async {
        use super::{client_runs_thermal_suite_over_grpc::HostProcess, support};
        time::timeout(support::SYSTEM_HANG_GUARD, async {
            // A Declared Identifier Is Missing Until Secret Storage Holds It
            let root = support::tempdir()?;
            let credential_root = support::tempdir()?;
            let credentials = support::CredentialStore::start(credential_root.path()).await?;
            let mut plugin = PluginProcess::start(&support::secrets_fixture()?, true, &support::settings().placement).await?;
            let process = HostProcess::start_with_environment(root.path(), &credentials.environment).await?;
            let channel = Endpoint::from_shared(process.url.clone())?.connect().await?;
            let client = Client::from_channel(channel, support::client_settings())?;
            let placement = PluginPlacement {
                kind: Some(plugin_placement::Kind::Remote(PluginRemote { url: plugin.endpoint().into() })),
            };
            let created = client.plugins.create("secret_reader", placement.clone(), PluginValue { enabled: true }).await?;
            support::plugin_state(&client.plugins, created.entry.unwrap(), dokime_protocol::host::PluginState::Ready).await?;
            let options = || PluginsSecretsListOptions {
                name: Some("secret_reader".into()),
                ..Default::default()
            };
            let missing = client.plugins.secrets.list_with(options()).await?;
            let identifiers = missing
                .secrets
                .iter()
                .map(|requirement| requirement.declaration.as_ref().unwrap().metadata.as_ref().unwrap().identifier.clone())
                .collect::<Vec<_>>();
            assert_eq!(identifiers, vec!["secrets.owned".to_owned()]);
            assert!(!missing.secrets[0].available);

            // Storing the Same Identifier Makes It Available, With No Binding in Between
            let initial = client.secrets.list().await?;
            client
                .secrets
                .set_with(
                    "secrets.owned",
                    SecretWritable {
                        metadata: Some(Metadata {
                            identifier: "secrets.owned".into(),
                            label: "Fixture Secret".into(),
                            ..Default::default()
                        }),
                        value: Some("fixture-secret-value".into()),
                    },
                    initial.generation.to_be_bytes().to_vec(),
                    SecretsSetOptions {
                        request_id: Some("save-owned".into()),
                        ..Default::default()
                    },
                )
                .await?;
            let stored = client.plugins.secrets.list_with(options()).await?;
            assert!(stored.secrets[0].available);
            process.close().await?;

            // Availability Is Derived Again After a Restart
            let process = HostProcess::start_with_environment(root.path(), &credentials.environment).await?;
            let channel = Endpoint::from_shared(process.url.clone())?.connect().await?;
            let client = Client::from_channel(channel, support::client_settings())?;
            let entry = client.plugins.get("secret_reader").await?.entry.unwrap();
            support::plugin_state(&client.plugins, entry, dokime_protocol::host::PluginState::Ready).await?;
            assert_eq!(client.plugins.secrets.list_with(options()).await?.secrets, stored.secrets);

            // Removing the Stored Secret Makes the Requirement Missing; a Deleted Entry Has No View
            let initial = client.secrets.list().await?;
            let deleted = client
                .secrets
                .delete_with(
                    vec!["secrets.owned".into()],
                    initial.generation.to_be_bytes().to_vec(),
                    SecretsDeleteOptions {
                        request_id: Some("remove-owned".into()),
                        ..Default::default()
                    },
                )
                .await?;
            assert!(!deleted.cleanup_pending);
            assert!(!client.plugins.secrets.list_with(options()).await?.secrets[0].available);
            let entry = client.plugins.get("secret_reader").await?.entry.unwrap();
            client.plugins.delete(entry.name, entry.revision).await?;
            assert!(client.plugins.secrets.list_with(options()).await.is_err());
            process.close().await?;
            plugin.close().await?;
            Ok::<(), Box<dyn error::Error>>(())
        })
        .await?
    }))
}

#[test]
fn declared_defaults_seed_only_missing_secrets() -> Result<(), Box<dyn error::Error>> {
    super::support::run(Box::pin(async {
        time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            // The Owner Stores a Password Before the Plugin Registers Its Factory Defaults
            let root = super::support::tempdir()?;
            let credential_root = super::support::tempdir()?;
            let credentials = super::support::CredentialStore::start(credential_root.path()).await?;
            let settings = super::support::settings();
            let mut plugin = PluginProcess::start_with_environment(
                &super::support::secrets_fixture()?,
                true,
                &settings.placement,
                &[("DOKIME_SECRET_FIXTURE_DEFAULTS".into(), "1".into())],
            )
            .await?;
            let process =
                super::client_runs_thermal_suite_over_grpc::HostProcess::start_with_environment(root.path(), &credentials.environment)
                    .await?;
            let channel = Endpoint::from_shared(process.url.clone())?.connect().await?;
            let client = Client::from_channel(channel, super::support::client_settings())?;
            let initial = client.secrets.list().await?;
            client
                .secrets
                .set_with(
                    "example.ftp_password",
                    SecretWritable {
                        metadata: Some(Metadata {
                            identifier: "example.ftp_password".into(),
                            label: "Owner Password".into(),
                            ..Default::default()
                        }),
                        value: Some("owner-password".into()),
                    },
                    initial.generation.to_be_bytes().to_vec(),
                    SecretsSetOptions {
                        request_id: Some("save-password".into()),
                        ..Default::default()
                    },
                )
                .await?;

            // Registration Seeds the Missing User in the Same Pass That Keeps the Stored Password
            let mut catalog = client.secrets.watch().await?;
            let placement = PluginPlacement {
                kind: Some(plugin_placement::Kind::Remote(PluginRemote { url: plugin.endpoint().into() })),
            };
            let created = client.plugins.create("secret_defaults", placement, PluginValue { enabled: true }).await?;
            super::support::plugin_state(&client.plugins, created.entry.unwrap(), dokime_protocol::host::PluginState::Ready).await?;
            loop {
                let frame = catalog.next().await?.ok_or("Await the Seeded Default: Reopen the Closed Secret Watch")?;
                if frame
                    .entries
                    .iter()
                    .any(|entry| entry.metadata.as_ref().is_some_and(|metadata| metadata.identifier == "example.ftp_user"))
                {
                    break;
                }
            }
            let requirements = client
                .plugins
                .secrets
                .list_with(PluginsSecretsListOptions {
                    name: Some("secret_defaults".into()),
                    ..Default::default()
                })
                .await?;
            assert_eq!(requirements.secrets.len(), 2);
            assert!(requirements.secrets.iter().all(|requirement| requirement.available));
            assert!(requirements.secrets.iter().all(|requirement| requirement.declaration.as_ref().unwrap().default.is_none()));

            // Lookups Stay Direct: the Plugin Reads the Seeded Default and the Owner's Password
            assert_eq!(read(&client, "secret_defaults", "example.ftp_user").await?.value, "factory-user");
            assert_eq!(read(&client, "secret_defaults", "example.ftp_password").await?.value, "owner-password");

            process.close().await?;
            plugin.close().await?;
            Ok::<(), Box<dyn error::Error>>(())
        })
        .await?
    }))
}

#[test]
fn plugin_reads_only_declared_secrets() -> Result<(), Box<dyn error::Error>> {
    super::support::run(Box::pin(async {
        time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            // Connect Two Plugins with Different Secret Declarations
            let root = super::support::tempdir()?;
            let credential_root = super::support::tempdir()?;
            let credentials = super::support::CredentialStore::start(credential_root.path()).await?;
            let settings = super::support::settings();
            let executable = super::support::secrets_fixture()?;
            let mut reader = PluginProcess::start(&executable, true, &settings.placement).await?;
            let mut owner = PluginProcess::start_with_environment(
                &executable,
                true,
                &settings.placement,
                &[("DOKIME_SECRET_FIXTURE_OWNER".into(), "1".into())],
            )
            .await?;
            let process =
                super::client_runs_thermal_suite_over_grpc::HostProcess::start_with_environment(root.path(), &credentials.environment)
                    .await?;
            let channel = Endpoint::from_shared(process.url.clone())?.connect().await?;
            let client = Client::from_channel(channel.clone(), super::support::client_settings())?;
            let reader_entry = client
                .plugins
                .create(
                    "secret_reader",
                    PluginPlacement {
                        kind: Some(plugin_placement::Kind::Remote(PluginRemote { url: reader.endpoint().into() })),
                    },
                    PluginValue { enabled: true },
                )
                .await?
                .entry
                .unwrap();
            let reader_entry =
                super::support::plugin_state(&client.plugins, reader_entry, dokime_protocol::host::PluginState::Ready).await?;
            assert_eq!(reader_entry.state, PluginState::Ready as i32, "{reader_entry:?}");
            let owner_entry = client
                .plugins
                .create(
                    "secret_owner",
                    PluginPlacement {
                        kind: Some(plugin_placement::Kind::Remote(PluginRemote { url: owner.endpoint().into() })),
                    },
                    PluginValue { enabled: true },
                )
                .await?
                .entry
                .unwrap();
            let owner_entry = super::support::plugin_state(&client.plugins, owner_entry, dokime_protocol::host::PluginState::Ready).await?;
            assert_eq!(owner_entry.state, PluginState::Ready as i32, "{owner_entry:?}");
            let secrets = Client::from_channel(channel, super::support::client_settings())?.secrets.clone();

            // Administrative Writes and Reads Need No Plugin Declaration
            for identifier in ["secrets.owned", "secrets.other", "secrets.text"] {
                let initial = secrets.list().await?;
                secrets
                    .set_with(
                        identifier,
                        SecretWritable {
                            metadata: Some(Metadata {
                                identifier: identifier.into(),
                                label: "Fixture Secret".into(),
                                ..Default::default()
                            }),
                            value: Some("fixture-secret-value".into()),
                        },
                        initial.generation.to_be_bytes().to_vec(),
                        SecretsSetOptions {
                            request_id: Some(format!("save-{identifier}")),
                            ..Default::default()
                        },
                    )
                    .await?;
                let actual = secrets.get(identifier).await?;
                assert_eq!(actual.value.unwrap().value.as_deref(), Some("fixture-secret-value"));
            }

            // Each Declared Identifier Names Its Stored Secret Directly
            for (name, identifier) in [("secret_reader", "secrets.owned"), ("secret_owner", "secrets.other")] {
                let requirements = client
                    .plugins
                    .secrets
                    .list_with(PluginsSecretsListOptions {
                        name: Some(name.into()),
                        ..Default::default()
                    })
                    .await?;
                assert_eq!(requirements.secrets.len(), 1);
                assert_eq!(requirements.secrets[0].declaration.as_ref().unwrap().metadata.as_ref().unwrap().identifier, identifier);
                assert!(requirements.secrets[0].available);
            }

            // Each Plugin Can Read Its Own Declared Secret
            let own = read(&client, "secret_reader", "secrets.owned").await?;
            assert_eq!(own.value, "fixture-secret-value");
            assert!(own.refusal.is_empty());
            let other = read(&client, "secret_owner", "secrets.other").await?;
            assert_eq!(other, own);

            // Another Plugin's Declaration Does Not Grant Access
            let existing = read(&client, "secret_reader", "secrets.other").await?;
            assert!(existing.value.is_empty());
            assert!(!existing.refusal.is_empty());

            // The Same Identifier Has the Same Refusal After Administrative Deletion
            let initial = secrets.list().await?;
            let deleted = secrets
                .delete_with(
                    vec!["secrets.other".into()],
                    initial.generation.to_be_bytes().to_vec(),
                    SecretsDeleteOptions {
                        request_id: Some("remove-other".into()),
                        ..Default::default()
                    },
                )
                .await?;
            assert!(!deleted.cleanup_pending);
            let absent = read(&client, "secret_reader", "secrets.other").await?;
            assert_eq!(absent, existing);

            // A Declared but Missing Secret Retains Its Store Failure
            let missing = read(&client, "secret_owner", "secrets.other").await?;
            assert!(missing.value.is_empty());
            assert!(!missing.refusal.is_empty());

            // A Text Setting Is Not a Secret Declaration
            let text = read(&client, "secret_reader", "secrets.text").await?;
            assert!(text.value.is_empty());
            assert!(!text.refusal.is_empty());

            // Remove Every Credential Created by This Story
            let initial = secrets.list().await?;
            let deleted = secrets
                .delete_with(
                    vec!["secrets.owned".into(), "secrets.text".into()],
                    initial.generation.to_be_bytes().to_vec(),
                    SecretsDeleteOptions {
                        request_id: Some("cleanup".into()),
                        ..Default::default()
                    },
                )
                .await?;
            assert!(!deleted.cleanup_pending);
            assert!(secrets.list().await?.entries.is_empty());

            process.close().await?;
            reader.close().await?;
            owner.close().await?;
            Ok::<(), Box<dyn error::Error>>(())
        })
        .await?
    }))
}
