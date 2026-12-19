/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Desktop Plugin Installs Upgrade an Installed Plugin in Place

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::env::consts::EXE_SUFFIX;
use std::error::Error;

// Third Party Imports
use sha2::{Digest, Sha256};

// Local Imports
use dokime_client_internal::{FilesGetOptions, FilesUploadsAppendOptions, FilesUploadsCreateOptions, FilesUploadsPublishOptions};
use dokime_client_internal::{PluginsDeleteOptions, PluginsGetOptions, PluginsListOptions};
use dokime_gui::connection::host::{Connection, Session};
use dokime_sdk::{FileMetadata, FileReference};
use harmos_protocol::host::{PluginEntry, PluginState, plugin_placement};
use harmos_runtime::bundle::Manifest;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

// A Bundle Around One Sidecar Executable, Named and Versioned by Its Manifest Identity.
fn bundle(executable: &[u8], version: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let target = if cfg!(windows) { "x86_64-pc-windows-msvc" } else { "x86_64-unknown-linux-gnu" };
    let filename = format!("bin/fixture{EXE_SUFFIX}");
    let compatibility = br#"{"schema":1,"requires_dokime":">=0.1.0"}"#;
    let hex = |bytes: &[u8]| Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    let manifest: Manifest = serde_json::from_value(serde_json::json!({
        "schema": 1,
        "identity": { "name": "thermal", "version": version, "description": "Thermal Fixture" },
        "files": [
            { "path": filename, "size": executable.len(), "sha256": hex(executable),
              "executable": { "facility": "sidecar", "target": target, "registrations": [] } },
            { "path": "dokime.json", "size": compatibility.len(), "sha256": hex(compatibility) }
        ]
    }))?;
    let manifest = serde_json::to_vec(&manifest)?;
    let mut archive = tar::Builder::new(Vec::new());
    for (path, bytes) in
        [("manifest.json", manifest.as_slice()), (filename.as_str(), executable), ("dokime.json", compatibility.as_slice())]
    {
        let mut header = tar::Header::new_ustar();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_uid(0);
        header.set_gid(0);
        header.set_mtime(0);
        header.set_size(bytes.len() as u64);
        header.set_mode(if path == filename { 0o755 } else { 0o644 });
        header.set_cksum();
        archive.append_data(&mut header, path, bytes)?;
    }
    Ok(archive.into_inner()?)
}

// Upload a Bundle and Install It the Way the Desktop Shell Does.
async fn install(session: &Session, bytes: Vec<u8>) -> Result<(PluginEntry, FileReference), Box<dyn Error>> {
    let plugin = dokime_packaging::bundle::read(&bytes).map_err(|error| error.to_string())?.manifest().identity.name.clone();
    let uploads = &session.client().files.uploads;
    let digest = Sha256::digest(&bytes).to_vec();
    let metadata = FileMetadata {
        media_type: "application/vnd.dokime.plugin".into(),
        expected_length: Some(bytes.len() as u64),
        expected_sha256: Some(digest.clone()),
        ..Default::default()
    };
    let created = uploads
        .create_with(
            metadata,
            FilesUploadsCreateOptions {
                context: session.call_options()?,
                ..Default::default()
            },
        )
        .await?;
    let upload = created.upload.ok_or("Upload Bundle: Missing Upload")?;
    for (index, chunk) in bytes.chunks(created.chunk_bytes as usize).enumerate() {
        let options = FilesUploadsAppendOptions {
            context: session.call_options()?,
            ..Default::default()
        };
        uploads.append_with(upload.clone(), index as u64 * created.chunk_bytes, chunk.to_vec(), options).await?;
    }
    let options = FilesUploadsPublishOptions {
        context: session.call_options()?,
        ..Default::default()
    };
    let file =
        uploads.publish_with(upload, bytes.len() as u64, digest, options).await?.upload.ok_or("Publish Bundle: Missing Reference")?;
    Ok((session.install_plugin(&plugin, file.clone()).await?, file))
}

fn digest(entry: &PluginEntry) -> Vec<u8> {
    match entry.placement.as_ref().and_then(|placement| placement.kind.as_ref()) {
        Some(plugin_placement::Kind::Managed(managed)) => managed.sha256.clone(),
        _ => panic!("Read Managed Bundle: {} Is Not a Managed Entry", entry.name),
    }
}

/* === Tests === */

#[test]
fn installing_a_bundle_upgrades_or_reclaims_its_plugin_entry() -> Result<(), Box<dyn Error>> {
    dokime_gui::test_support::run(async {
        let executable = std::fs::read(dokime_gui::test_support::fixture("dokime-rust-thermal"))?;
        let root = dokime_gui::test_support::tempdir()?;
        let mut owner = Connection::new(super::host::settings())?;
        let session = owner.start(root.path()).await?;

        // A First Install Serves the Plugin's Declared Streams
        let (first, uploaded) = install(&session, bundle(&executable, "1.0.0")?).await?;
        assert_eq!(first.state, PluginState::Ready as i32);
        let declarations = first.description.as_ref().and_then(|description| description.declarations.as_ref()).unwrap();
        assert!(!declarations.streams.is_empty(), "the fixture declares streams");

        // The Host Keeps the Bundle Only in Its Plugins Folder, Not as Uploaded Content Too
        let options = FilesGetOptions {
            context: session.call_options()?,
            ..Default::default()
        };
        assert!(session.client().files.get_with(uploaded, options).await.is_err(), "the uploaded bundle is released");

        // A Newer Bundle Replaces the Same Entry and Keeps Its Streams
        let (second, _) = install(&session, bundle(&executable, "2.0.0")?).await?;
        assert_eq!(second.name, first.name);
        assert_eq!(second.state, PluginState::Ready as i32);
        assert_eq!(second.description.as_ref().unwrap().version, "2.0.0");
        assert_eq!(second.declarations_digest, first.declarations_digest);
        let options = PluginsListOptions {
            context: session.call_options()?,
            ..Default::default()
        };
        assert_eq!(session.client().plugins.list_with(options).await?.entries.len(), 1);

        // A Bundle That Cannot Start Restores the Serving Version
        let broken = install(&session, bundle(b"#!/bin/sh\nexit 3\n", "3.0.0")?).await;
        assert!(broken.is_err());
        let restored = session
            .client()
            .plugins
            .get_with(
                first.name.clone(),
                PluginsGetOptions {
                    context: session.call_options()?,
                    ..Default::default()
                },
            )
            .await?
            .entry
            .unwrap();
        assert_eq!(restored.description.as_ref().unwrap().version, "2.0.0");
        assert_eq!(digest(&restored), digest(&second));
        assert_eq!(restored.state, PluginState::Ready as i32);
        assert_eq!(
            session
                .client()
                .plugins
                .list_with(PluginsListOptions {
                    context: session.call_options()?,
                    ..Default::default()
                })
                .await?
                .entries
                .len(),
            1
        );

        // A Removed Plugin Installed Again Reclaims the Streams It Owned
        let options = PluginsDeleteOptions { context: session.call_options()? };
        session.client().plugins.delete_with(restored.name.clone(), restored.revision.clone(), options).await?;
        let (reinstalled, _) = install(&session, bundle(&executable, "2.0.0")?).await?;
        assert_eq!(reinstalled.name, first.name);
        assert_eq!(reinstalled.state, PluginState::Ready as i32);
        assert_eq!(reinstalled.declarations_digest, first.declarations_digest);

        owner.close().await?;
        Ok(())
    })
}
