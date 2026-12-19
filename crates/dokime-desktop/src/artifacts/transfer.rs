// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::{connection::host::Session, document::context};
use dokime_client_internal as api;
use dokime_sdk::{ArtifactMetadata, ArtifactScope};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};
use tonic::Status;

pub(super) fn io(error: std::io::Error) -> Status {
    Status::internal(error.to_string())
}

pub(crate) async fn list(host: Session, id: String) -> Result<Vec<ArtifactMetadata>, Status> {
    let scope = ArtifactScope {
        execution_id: Some(id),
        ..Default::default()
    };
    let mut options = api::ContentArtifactsListOptions {
        context: context(&host)?,
        ..Default::default()
    };
    let mut files = vec![];
    loop {
        let page = host.client().content.artifacts.list_with(scope.clone(), options.clone()).await?;
        files.extend(page.artifacts);
        if page.next_page_token.is_empty() {
            return Ok(files);
        }
        options.page = Some(api::PageRequest {
            page_token: page.next_page_token,
            ..Default::default()
        });
        options.at = page.resolved_at;
    }
}

pub(super) async fn upload(host: Session, id: String, path: PathBuf) -> Result<(), Status> {
    let mut file = std::fs::File::open(&path).map_err(io)?;
    let name = path.file_name().and_then(|s| s.to_str()).ok_or_else(|| Status::invalid_argument("Invalid filename"))?;
    let request = format!("desktop-{}-{}", std::process::id(), time::OffsetDateTime::now_utc().unix_timestamp_nanos());
    let uploads = &host.client().files.uploads;
    let metadata = harmos_protocol::model::FileMetadata {
        id: request.clone(),
        scope: Some(format!("execution/{id}")),
        media_type: "application/octet-stream".into(),
        expected_length: Some(file.metadata().map_err(io)?.len()),
        ..Default::default()
    };
    let opened = uploads
        .create_with(
            metadata,
            api::FilesUploadsCreateOptions {
                request_id: Some(format!("{request}-open")),
                context: context(&host)?,
            },
        )
        .await?;
    let missing = || Status::data_loss("Missing upload reference");
    let mut handle = opened.upload.ok_or_else(missing)?;
    let mut bytes = vec![0; opened.chunk_bytes.clamp(1, 256 * 1024) as usize];
    let mut offset = 0;
    let mut hash = Sha256::new();
    loop {
        let n = file.read(&mut bytes).map_err(io)?;
        if n == 0 {
            break;
        }
        hash.update(&bytes[..n]);
        let reply = uploads
            .append_with(
                handle,
                offset,
                bytes[..n].to_vec(),
                api::FilesUploadsAppendOptions {
                    context: context(&host)?,
                    request_id: Some(format!("{request}-{offset}")),
                },
            )
            .await?;
        handle = reply.upload.ok_or_else(missing)?;
        offset += n as u64;
    }
    let published = uploads
        .publish_with(
            handle,
            offset,
            hash.finalize().to_vec(),
            api::FilesUploadsPublishOptions {
                context: context(&host)?,
                request_id: Some(format!("{request}-publish")),
            },
        )
        .await?;
    host.client()
        .content
        .artifacts
        .create_with(
            published.upload.ok_or_else(missing)?,
            name,
            "application/octet-stream",
            api::ContentArtifactsCreateOptions {
                scope: Some(ArtifactScope {
                    execution_id: Some(id),
                    ..Default::default()
                }),
                request_id: Some(request),
                context: context(&host)?,
                ..Default::default()
            },
        )
        .await?;
    Ok(())
}

pub(super) async fn follow(host: &Session, id: String, mut append: impl FnMut(&[u8]) -> Result<(), Status>) -> Result<(), Status> {
    let artifact = host
        .client()
        .content
        .artifacts
        .get_with(
            id,
            api::ContentArtifactsGetOptions {
                context: context(host)?,
                ..Default::default()
            },
        )
        .await?;
    let mut stream = host
        .client()
        .files
        .watch_with(
            0,
            api::FilesWatchOptions {
                file: artifact.file,
                upload: artifact.upload,
                context: context(host)?,
                ..Default::default()
            },
        )
        .await?;
    let mut offset = 0;
    while let Some(page) = stream.next().await? {
        if let Some(data) = page.data {
            if offset != data.offset {
                return Err(Status::data_loss("Missing file data"));
            }
            append(&data.bytes)?;
            offset += data.bytes.len() as u64;
        }
        if let Some(done) = page.completion {
            if done.bytes != offset {
                return Err(Status::data_loss("Incomplete file"));
            }
            return Ok(());
        }
    }
    Err(Status::unavailable("File stream ended"))
}

pub(super) async fn download(host: Session, id: String, path: &Path) -> Result<(), Status> {
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().ok_or_else(|| Status::invalid_argument("Missing destination"))?).map_err(io)?;
    follow(&host, id, |bytes| file.write_all(bytes).map_err(io)).await?;
    file.persist(path).map_err(|e| io(e.error))?;
    Ok(())
}
