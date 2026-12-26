// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::connection::host::{Error, Session};
use dokime_client_internal::{
    FilesUploadsAppendOptions, FilesUploadsCreateOptions, FilesUploadsDeleteOptions, FilesUploadsPublishOptions, PluginsCreateOptions,
};
use dokime_sdk::{FileMetadata, Upload};
use harmos_protocol::host::{PluginEntry, PluginManaged, PluginPlacement, PluginValue, plugin_placement};
use sha2::{Digest, Sha256};
use tonic::Status;

pub(super) use dokime_runtime::policy::INSTALL_DISABLED;

pub(super) async fn install(session: Session, path: std::path::PathBuf) -> Result<(), Status> {
    let bytes = read_archive(path, crate::organization::plugin_installs_allowed()).await?;
    upload(session, bytes).await.map(drop).map_err(|message| match message.as_str() {
        INSTALL_DISABLED => Status::permission_denied(message),
        _ => Status::invalid_argument(message),
    })
}

async fn read_archive(path: std::path::PathBuf, allowed: bool) -> Result<Vec<u8>, Status> {
    if !allowed {
        return Err(Status::permission_denied(INSTALL_DISABLED));
    }
    tokio::task::spawn_blocking(move || {
        use std::io::Read;
        let mut bytes = Vec::new();
        let limit = 512 * 1024 * 1024;
        std::fs::File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > limit {
            return Err(std::io::Error::other("Archive too large"));
        }
        Ok(bytes)
    })
    .await
    .map_err(|_| Status::internal("Open plugin"))?
    .map_err(|_| Status::invalid_argument("Open plugin"))
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}
async fn upload(session: Session, bytes: Vec<u8>) -> Result<PluginEntry, String> {
    // The Bundle's Plugin Identity Selects the Installed Entry an Upgrade Replaces.
    let checking = move || dokime_packaging::bundle::read(&bytes).map(|bundle| (bundle.manifest().identity.name.clone(), bytes));
    let checked = tokio::task::spawn_blocking(checking).await.map_err(text)?;
    let (plugin, bytes) = checked.map_err(|error| format!("The plugin bundle is not valid: {error}"))?;
    let size_bytes = bytes.len() as u64;
    let hashing = move || (Sha256::digest(&bytes).to_vec(), bytes);
    let (digest, bytes) = tokio::task::spawn_blocking(hashing).await.map_err(text)?;
    let client = session.client();
    let name = format!("plugin_{}", uuid::Uuid::now_v7().simple());
    let metadata = FileMetadata {
        id: name.clone(),
        media_type: "application/vnd.dokime.plugin".into(),
        expected_length: Some(size_bytes),
        expected_sha256: Some(digest.clone()),
        ..Default::default()
    };
    let options = FilesUploadsCreateOptions {
        request_id: Some(format!("{name}/upload")),
        context: session.call_options().map_err(text)?,
    };
    let created = session.execute("Files.Uploads.Create", client.files.uploads.create_with(metadata, options)).await.map_err(text)?;
    let mut upload: Upload = created.upload.ok_or("Install Plugin: Host Omitted Its Upload")?;
    let mut published = false;
    let result = async {
        let chunk_bytes = usize::try_from(created.chunk_bytes).map_err(text)?;
        if chunk_bytes == 0 || created.chunk_bytes >= created.message_bytes {
            return Err("Install Plugin: Host Returned Invalid Transfer Limits".into());
        }
        let mut offset = 0;
        for chunk in bytes.chunks(chunk_bytes) {
            let options = FilesUploadsAppendOptions {
                request_id: Some(format!("{name}/append/{offset}")),
                context: session.call_options().map_err(text)?,
            };
            let reply = session
                .execute("Files.Uploads.Append", client.files.uploads.append_with(upload.clone(), offset, chunk.to_vec(), options))
                .await
                .map_err(text)?;
            upload = reply.upload.ok_or("Install Plugin: Host Omitted Upload Progress")?;
            offset += chunk.len() as u64;
            if upload.accepted_length != offset {
                return Err("Install Plugin: Host Accepted a Different Byte Offset".into());
            }
        }
        let options = FilesUploadsPublishOptions {
            request_id: Some(format!("{name}/publish")),
            context: session.call_options().map_err(text)?,
        };
        let reply = session
            .execute("Files.Uploads.Publish", client.files.uploads.publish_with(upload.clone(), size_bytes, digest.clone(), options))
            .await
            .map_err(text)?;
        published = true;
        let file = reply.upload.ok_or("Install Plugin: Host Omitted Its Published File")?;
        if file.length != size_bytes || file.sha256 != digest {
            return Err("Install Plugin: Published File Length or SHA-256 Changed".into());
        }
        // Upgrades replace the same managed entry. Allow time to start the new environment.
        let placement = PluginPlacement {
            kind: Some(plugin_placement::Kind::Managed(PluginManaged { sha256: file.sha256.clone() })),
        };
        let installing = session.with_timeout(std::time::Duration::from_secs(360));
        let options = PluginsCreateOptions {
            bundle: Some(file),
            context: installing.call_options().map_err(text)?,
            ..Default::default()
        };
        let create = installing.client().plugins.create_with(plugin, placement, PluginValue { enabled: true }, options);
        installing.execute("Plugins.Create", create).await.map_err(|error| match error {
            Error::Rpc(status) => crate::client::reason(&status).to_owned(),
            error => text(error),
        })
    }
    .await;
    if result.is_err() && !published {
        let options = FilesUploadsDeleteOptions {
            request_id: Some(format!("{name}/abandon")),
            context: session.call_options().map_err(text)?,
        };
        session
            .execute("Files.Uploads.Delete", client.files.uploads.delete_with(upload, options))
            .await
            .map_err(|error| format!("Abandon Plugin Upload After {result:?}: {error}"))?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn install_refuses_before_opening_the_archive() {
        let error = read_archive("missing.dokime".into(), false).await.unwrap_err();
        assert_eq!(error.code(), tonic::Code::PermissionDenied);
        assert_eq!(error.message(), "Your organization's policy turns off plugin installs");
    }
}
