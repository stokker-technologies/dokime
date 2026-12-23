// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::{
    connection::host::{Session, Watch},
    document::context,
};
use dokime_client_internal as api;
use dokime_sdk::{ArtifactMetadata, ArtifactScope, EvidenceScope};
use harmos_protocol::model::FileReference;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};
use tonic::Status;

pub(super) fn io(error: std::io::Error) -> Status {
    Status::internal(error.to_string())
}

pub(super) async fn list(host: &Session, scope: &EvidenceScope) -> Result<Vec<ArtifactMetadata>, Status> {
    if let Some(template) = &scope.template_id {
        let cycle = scope.cycle_id.as_deref().filter(|id| !id.is_empty()).ok_or_else(|| Status::invalid_argument("Select a cycle."))?;
        let runs = crate::cycle::data::executions(host, cycle, String::new(), vec![template.clone()]).await?;
        let mut reads = tokio::task::JoinSet::new();
        let mut artifacts = vec![vec![]; runs.len()];
        for (index, run) in runs.into_iter().filter_map(|run| run.summary).enumerate() {
            if scope.case_id.as_ref().is_some_and(|id| *id != run.case_id)
                || scope.execution_id.as_ref().is_some_and(|id| *id != run.execution_id)
            {
                continue;
            }
            let host = host.clone();
            let scope = ArtifactScope {
                execution_id: Some(run.execution_id),
                ..Default::default()
            };
            reads.spawn(async move { (index, files(&host, scope).await) });
        }
        while let Some(result) = reads.join_next().await {
            let (index, files) = result.map_err(|_| Status::internal("Reload the artifacts."))?;
            artifacts[index] = files?;
        }
        return Ok(artifacts.into_iter().flatten().collect());
    }
    let scope = ArtifactScope {
        cycle_id: scope.cycle_id.clone(),
        case_id: scope.case_id.clone(),
        execution_id: scope.execution_id.clone(),
    };
    files(host, scope).await
}

async fn files(host: &Session, scope: ArtifactScope) -> Result<Vec<ArtifactMetadata>, Status> {
    let mut options = api::ContentArtifactsListOptions {
        context: context(host)?,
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

pub(crate) fn filename(path: &Path) -> Result<&str, Status> {
    path.file_name().and_then(|s| s.to_str()).ok_or_else(|| Status::invalid_argument("Invalid filename"))
}

/// Store a local file on the host, in `scope` or, without one, for any execution to use.
pub(crate) async fn publish(host: &Session, scope: Option<String>, media_type: &str, path: &Path) -> Result<FileReference, Status> {
    let mut file = std::fs::File::open(path).map_err(io)?;
    let request = format!("desktop-{}-{}", std::process::id(), time::OffsetDateTime::now_utc().unix_timestamp_nanos());
    let uploads = &host.client().files.uploads;
    let metadata = harmos_protocol::model::FileMetadata {
        id: request.clone(),
        scope,
        media_type: media_type.into(),
        expected_length: Some(file.metadata().map_err(io)?.len()),
        ..Default::default()
    };
    let opened = uploads
        .create_with(
            metadata,
            api::FilesUploadsCreateOptions {
                request_id: Some(format!("{request}-open")),
                context: context(host)?,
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
                    context: context(host)?,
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
                context: context(host)?,
                request_id: Some(format!("{request}-publish")),
            },
        )
        .await?;
    published.upload.ok_or_else(missing)
}

pub(super) async fn upload(host: Session, id: String, folder: String, path: PathBuf) -> Result<(), Status> {
    let name = super::folders::join(&folder, filename(&path)?);
    let file = publish(&host, Some(format!("execution/{id}")), "application/octet-stream", &path).await?;
    let request = file.metadata.as_ref().map(|m| m.id.clone());
    host.client()
        .content
        .artifacts
        .create_with(
            file,
            name,
            // The Host Tells the Type From the Name, as for Every Other Artifact.
            "",
            api::ContentArtifactsCreateOptions {
                scope: Some(ArtifactScope {
                    execution_id: Some(id),
                    ..Default::default()
                }),
                request_id: request,
                context: context(&host)?,
                ..Default::default()
            },
        )
        .await?;
    Ok(())
}

/// Give each artifact its new filename, in turn.
pub(super) async fn relocate(host: &Session, moves: Vec<(String, String)>) -> Result<(), Status> {
    for (id, filename) in moves {
        let options = api::ContentArtifactsMoveOptions {
            context: context(host)?,
            ..Default::default()
        };
        host.client().content.artifacts.move_with(id, filename, options).await?;
    }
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
    let options = api::FilesWatchOptions {
        file: artifact.file,
        upload: artifact.upload,
        context: context(host)?,
        ..Default::default()
    };
    let mut offset = 0;
    loop {
        let mut stream = Watch::open(host.client().files.watch_with(offset, options.clone())).await?;
        loop {
            let page = match stream.next().await {
                Err(error) if error.code() == tonic::Code::DeadlineExceeded => break,
                other => other?.ok_or_else(|| Status::data_loss("File transfer ended early. Retry the download."))?,
            };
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
    }
}

pub(super) async fn download(host: Session, id: String, path: &Path) -> Result<(), Status> {
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().ok_or_else(|| Status::invalid_argument("Missing destination"))?).map_err(io)?;
    follow(&host, id, |bytes| file.write_all(bytes).map_err(io)).await?;
    file.persist(path).map_err(|e| io(e.error))?;
    Ok(())
}

/// Copy a stored file to `path`, which only appears once every byte has arrived.
pub(crate) async fn save(host: &Session, file: FileReference, path: &Path) -> Result<(), Status> {
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new("."))).map_err(io)?;
    let mut offset = 0;
    while offset < file.length {
        let options = api::FilesReadOptions {
            context: context(host)?,
            ..Default::default()
        };
        let chunk = host.client().files.read_with(file.clone(), offset, 1048576, options).await?;
        if chunk.data.is_empty()
            || chunk.sha256 != file.sha256
            || chunk.total_length != file.length
            || offset + chunk.data.len() as u64 > chunk.total_length
        {
            return Err(Status::data_loss("Incomplete file"));
        }
        temp.write_all(&chunk.data).map_err(io)?;
        offset += chunk.data.len() as u64;
    }
    temp.persist(path).map_err(|e| io(e.error))?;
    Ok(())
}
