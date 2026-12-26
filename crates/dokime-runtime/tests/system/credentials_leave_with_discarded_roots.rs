/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Discarded Story Roots Remove Their Credentials

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    error::Error,
    fs, io, panic,
    path::Path,
    sync::{Arc, Barrier, Mutex},
    thread,
};

// Third Party Imports
use tonic::transport::Endpoint;
use uuid::Uuid;

// Local Imports
use dokime::Metadata;
use dokime::SecretWritable;
use dokime_client_internal::Client;
use dokime_client_internal::SecretsSetOptions;
use dokime_runtime::credentials::{Entry, Vault};
use dokime_storage::Store;
/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(serde::Deserialize)]
struct AccessPointer {
    revision: u64,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/// The Vault Entry Holding the Root's Current Access Key.
fn access_key(store: &Store, namespace: &dokime_runtime::CredentialNamespace) -> (Vault, String) {
    let pointer: AccessPointer = store.host_settings().get("access").unwrap().unwrap();
    (Vault::new(namespace, store.identity()), format!("access:{}", pointer.revision))
}

/* === Tests === */

#[cfg(debug_assertions)]
#[test]
fn development_root_keeps_its_keys_and_refuses_to_replace_missing_ones() -> Result<(), Box<dyn Error>> {
    super::support::run(Box::pin(async {
        let root = super::support::tempdir()?;
        let data = root.path().join("data");
        let start = || {
            let mut settings = super::support::settings();
            settings.credentials = Default::default();
            dokime_runtime::services::serve_private(&data, settings, super::support::service_settings())
        };
        start().await?.close().await?;
        let namespace = super::support::under(&data);
        let store = Store::open(&data)?;
        let (vault, name) = access_key(&store, &namespace);
        drop(store);
        let key = vault.get(&name)?;
        assert!(!key.is_empty());
        start().await?.close().await?;
        assert!(vault.get(&name)?.as_str() == key.as_str());

        // Model a root whose credentials live elsewhere using only disposable files.
        let folder = data.join("credentials");
        fs::rename(&folder, root.path().join("original"))?;
        let error = start().await.err().ok_or("Started without the original credentials")?;
        assert!(error.to_string().contains("DOKIME_CREDENTIAL_NAMESPACE"));
        assert!(!folder.exists());
        Ok(())
    }))
}

#[test]
fn concurrent_hosts_remove_credentials_across_processes() {
    let barrier = Arc::new(Barrier::new(2));
    let names = thread::scope(|scope| {
        let workers: Vec<_> = (0..2)
            .map(|_| {
                let barrier = barrier.clone();
                scope.spawn(move || {
                    super::support::run(Box::pin(async move {
                        let root = super::support::tempdir().unwrap();
                        let process = super::client_runs_thermal_suite_over_grpc::HostProcess::start(root.path()).await.unwrap();
                        let store = Store::open(root.path()).unwrap();
                        let (vault, name) = access_key(&store, &super::support::under(root.path()));
                        assert!(!vault.get(&name).unwrap().is_empty());
                        tokio::task::spawn_blocking(move || barrier.wait()).await.unwrap();
                        process.close().await.unwrap();
                        drop(store);
                        drop(root);
                        // Read the Store on This Thread After the Child Process Exits.
                        assert!(matches!(vault.get(&name), Err(keyring::Error::NoEntry)));
                        (vault, name)
                    }))
                })
            })
            .collect();
        workers.into_iter().map(|worker| worker.join().unwrap()).collect::<Vec<_>>()
    });
    for (vault, name) in names {
        assert!(matches!(vault.get(&name), Err(keyring::Error::NoEntry)));
    }
}

#[test]
fn failed_live_story_removes_its_access_credential() {
    let created = Arc::new(Mutex::new(None));
    let recorded = created.clone();
    let failure = panic::catch_unwind(move || {
        super::support::run(Box::pin(async {
            let root = super::support::tempdir().unwrap();
            let _process = super::client_runs_thermal_suite_over_grpc::HostProcess::start(root.path()).await.unwrap();
            let store = Store::open(root.path()).unwrap();
            let (vault, name) = access_key(&store, &super::support::under(root.path()));
            assert!(!vault.get(&name).unwrap().is_empty());
            *recorded.lock().unwrap() = Some((vault, name, root.path().to_owned()));
            panic!("Simulated Failure With a Live Host");
        }))
    });
    assert!(failure.is_err());
    let (vault, name, root) = created.lock().unwrap().take().expect("The Story Created Its Credential Before Failing");
    assert!(matches!(vault.get(&name), Err(keyring::Error::NoEntry)));
    assert!(!root.exists());
}

#[test]
fn credentials_leave_with_discarded_roots() -> Result<(), Box<dyn Error>> {
    super::support::run(Box::pin(async {
        tokio::time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            for fails in [false, true] {
                // Start Through the Product Journey and Read Its Published Credential by Name
                let root = super::support::tempdir()?;
                let process = super::client_runs_thermal_suite_over_grpc::HostProcess::start(root.path()).await?;
                let secrets =
                    Client::from_channel(Endpoint::from_shared(process.url.clone())?.connect().await?, super::support::client_settings())?
                        .secrets
                        .clone();
                let initial = secrets.list().await?;
                let value = Uuid::now_v7().to_string();
                secrets
                    .set_with(
                        "story.access",
                        SecretWritable {
                            metadata: Some(Metadata {
                                identifier: "story.access".into(),
                                label: "Story Access".into(),
                                ..Default::default()
                            }),
                            value: Some(value.clone()),
                        },
                        initial.generation.to_be_bytes().to_vec(),
                        SecretsSetOptions {
                            request_id: Some("credential".into()),
                            ..Default::default()
                        },
                    )
                    .await?;
                let store = Store::open(root.path())?;
                let host_id = store.identity().to_owned();
                let namespace = super::support::under(root.path());
                let (vault, access) = access_key(&store, &namespace);
                assert!(!vault.get(&access)?.is_empty());
                assert_eq!(vault.get("secret:story.access")?.as_str(), value);
                drop(store);

                // A Disposable Root Can Also Own a Nested Backend Root.
                let nested = root.path().join("nested");
                let child = super::client_runs_thermal_suite_over_grpc::HostProcess::start(&nested).await?;
                let store = Store::open(&nested)?;
                let nested_host_id = store.identity().to_owned();
                let nested_namespace = super::support::under(&nested);
                let (nested_vault, nested_access) = access_key(&store, &nested_namespace);
                assert!(!nested_vault.get(&nested_access)?.is_empty());
                drop(store);
                child.close().await?;
                process.close().await?;
                drop(Store::open(&root.path().join("storage-only"))?);

                // Finish or Unwind the Story Before Discarding Its Root
                if fails {
                    let failure = panic::catch_unwind(move || {
                        let _root = root;
                        panic!("Simulated Story Failure");
                    });
                    assert!(failure.is_err());
                } else {
                    drop(root);
                }

                // Fresh Reads Confirm Every Created Name Is Gone, Including Root Claims.
                for (vault, name) in [(&vault, access.as_str()), (&vault, "secret:story.access"), (&nested_vault, nested_access.as_str())] {
                    assert!(matches!(vault.get(name), Err(keyring::Error::NoEntry)), "Remove Test Credential {name}");
                }
                for (namespace, account) in [(namespace, host_id), (nested_namespace, nested_host_id)] {
                    let claim = Entry::new(&namespace.service("root"), &account)?;
                    assert!(matches!(claim.get_password(), Err(keyring::Error::NoEntry)), "Remove Root Claim {account}");
                }
            }
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}

fn copy_folder(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            copy_folder(&entry.path(), &to.join(entry.file_name()))?;
        } else {
            fs::copy(entry.path(), to.join(entry.file_name()))?;
        }
    }
    Ok(())
}

#[test]
fn copied_roots_never_remove_the_original_credentials() -> Result<(), Box<dyn Error>> {
    super::support::run(Box::pin(async {
        tokio::time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            // The Original Root Publishes an Access Key and a Stored Secret
            let root = super::support::tempdir()?;
            let server = dokime_runtime::services::serve(
                "127.0.0.1:0".parse()?,
                root.path(),
                super::support::settings(),
                super::support::service_settings(),
            )
            .await?;
            let secrets = Client::from_channel(
                Endpoint::from_shared(format!("http://{}", server.endpoint()))?.connect().await?,
                super::support::client_settings(),
            )?
            .secrets
            .clone();
            let initial = secrets.list().await?;
            let value = Uuid::now_v7().to_string();
            let request = SecretsSetOptions {
                request_id: Some("credential".into()),
                ..Default::default()
            };
            let writable = SecretWritable {
                metadata: Some(Metadata {
                    identifier: "story.copy".into(),
                    label: "Story Copy".into(),
                    ..Default::default()
                }),
                value: Some(value.clone()),
            };
            secrets.set_with("story.copy", writable, initial.generation.to_be_bytes().to_vec(), request).await?;
            server.close().await?;
            let store = Store::open(root.path())?;
            let host_id = store.identity().to_owned();
            let (vault, access) = access_key(&store, &super::support::namespace());
            let secret = "secret:story.copy";
            drop(store);

            // A Full Folder Copy Carries the Identity and Catalogs but Cannot Remove or Use Them
            let copy = super::support::tempdir()?;
            copy_folder(root.path(), copy.path())?;
            assert_eq!(fs::read_to_string(copy.path().join("backend-id"))?, host_id);
            assert!(dokime_runtime::services::remove_credentials(copy.path(), &super::support::namespace()).is_err());
            let opened = dokime_runtime::services::serve(
                "127.0.0.1:0".parse()?,
                copy.path(),
                super::support::settings(),
                super::support::service_settings(),
            )
            .await;
            assert!(opened.is_err());
            assert!(!vault.get(&access)?.is_empty());
            assert_eq!(vault.get(secret)?.as_str(), value);

            // The Copy Forgets Its Catalogs; the Original Still Owns and Removes Its Credentials
            dokime_runtime::services::detach_credentials(copy.path())?;
            drop(copy);
            assert_eq!(vault.get(secret)?.as_str(), value);
            dokime_runtime::services::remove_credentials(root.path(), &super::support::namespace())?;
            assert!(matches!(vault.get(&access), Err(keyring::Error::NoEntry)));
            assert!(matches!(vault.get(secret), Err(keyring::Error::NoEntry)));
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}

#[test]
fn earlier_keyring_slots_move_into_the_vault() -> Result<(), Box<dyn Error>> {
    super::support::run(Box::pin(async {
        tokio::time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            // A Root Saved by an Earlier Release Names Random Slots and Keeps Their Journals.
            let root = super::support::tempdir()?;
            serve(root.path()).await?.close().await?;
            let store = Store::open(root.path())?;
            let host_id = store.identity().to_owned();
            let settings = store.host_settings().clone();
            drop(store);
            let namespace = super::support::namespace();
            let earlier = |owner: &str, slot: &str| Entry::new(&namespace.service(owner), &format!("{host_id}:{slot}")).unwrap();
            let mut access: serde_json::Value = settings.get("access")?.ok_or("Read Access: Missing Publication")?;
            let vault = Vault::new(&namespace, &host_id);
            let key = format!("access:{}", access["revision"]);
            earlier("access", "access-slot").set_password(&vault.get(&key)?)?;
            vault.delete(&key)?;
            access["key_slot"] = "access-slot".into();
            settings.save("access", &access)?;
            settings.save("access-key-slots", &serde_json::json!({ "slots": ["access-slot", "retired-slot"] }))?;
            earlier("access", "retired-slot").set_password("retired")?;
            earlier("shared-secrets", "secret-slot").set_password("earlier value")?;
            let catalog = serde_json::json!({
                "generation": 4,
                "host_id": host_id,
                "entries": [{ "slot": "secret-slot", "metadata": { "identifier": "story.earlier", "label": "Earlier" } }],
            });
            settings.save("secrets", &catalog)?;
            settings.save("secret-key-slots", &serde_json::json!({ "host_id": host_id, "slots": ["secret-slot"] }))?;

            // Opening the Root Moves Every Value Into the Vault and Forgets the Slots.
            let server = serve(root.path()).await?;
            let secrets = Client::from_channel(
                Endpoint::from_shared(format!("http://{}", server.endpoint()))?.connect().await?,
                super::support::client_settings(),
            )?
            .secrets
            .clone();
            assert_eq!(secrets.get("story.earlier".to_owned()).await?.value.unwrap().value.as_deref(), Some("earlier value"));
            server.close().await?;
            for key in ["secret-key-slots", "access-key-slots"] {
                assert!(!settings.contains(key)?, "Forget {key}");
            }
            let access: serde_json::Value = settings.get("access")?.ok_or("Read Access: Missing Publication")?;
            assert!(access.get("key_slot").is_none());
            for (owner, slot) in [("access", "access-slot"), ("access", "retired-slot"), ("shared-secrets", "secret-slot")] {
                assert!(matches!(earlier(owner, slot).get_password(), Err(keyring::Error::NoEntry)), "Remove {owner} {slot}");
            }
            dokime_runtime::services::remove_credentials(root.path(), &namespace)?;
            assert!(matches!(vault.get("secret:story.earlier"), Err(keyring::Error::NoEntry)));
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}

async fn serve(root: &Path) -> dokime_runtime::Result<dokime_runtime::services::Server> {
    dokime_runtime::services::serve("127.0.0.1:0".parse().unwrap(), root, super::support::settings(), super::support::service_settings())
        .await
}
