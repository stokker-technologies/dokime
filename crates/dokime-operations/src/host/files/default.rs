/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// File Parameter Defaults

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use harmos_protocol::model::{FileMetadata, FileReference};
use prost::Message;
use uuid::Uuid;

// Local Imports
use super::{get, transfer};
use crate::host::{Context, storage::administration, views::hex};
use crate::{Error, Result};
use dokime_protocol::host::{FilesDefaultRequest, FilesDefaultResponse, FilesGetRequest};
use dokime_protocol::model::{FileSource, FileValue, FilesContribution, Parameter, Value, ValueType, parameter_expression, value};
use dokime_protocol::plugin::{FilesReadRequest, FilesReadResponse};
use dokime_storage::persisted::Scope;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Files/Default";
const SECTION: &str = "dokime.model.v1.FilesContribution";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: FilesDefaultRequest) -> Result<FilesDefaultResponse> {
    let suites = context.host.suites()?;
    let mut matches = suites.iter().filter(|(_, suite)| suite.metadata.as_ref().is_some_and(|m| m.identifier == request.suite_id));
    let (plugin, suite) = matches
        .next()
        .filter(|_| matches.next().is_none())
        .ok_or_else(|| Error::Invalid("Read Default: Choose One Registered Suite".into()))?;
    let field = suite
        .templates
        .iter()
        .find(|t| t.metadata.as_ref().is_some_and(|m| m.identifier == request.template_id))
        .and_then(|t| t.parameters.iter().find(|p| p.metadata.as_ref().is_some_and(|m| m.identifier == request.parameter)))
        .filter(|p| p.r#type == ValueType::File as i32)
        .ok_or_else(|| Error::NotFound(format!("Read Default: Select a File Parameter Named {}", request.parameter)))?;
    let file = stored(context, plugin, literal(field)?).await?;
    Ok(FilesDefaultResponse { file: Some(file) })
}

pub(crate) async fn resolve(context: &Context, plugin: &str, field: &Parameter, input: &mut FileValue, uploaded: bool) -> Result<()> {
    let name = &field.metadata.as_ref().unwrap().identifier;
    if invalid_name(&input.name) {
        return Err(Error::Invalid(format!("Plan Selection: Supply a File Name Without Folders for {name}")));
    }
    let file = if uploaded {
        let file = input.file.take().ok_or_else(|| Error::Invalid(format!("Plan Selection: Publish an Upload for {name}")))?;
        let metadata =
            file.metadata.as_ref().ok_or_else(|| Error::Invalid(format!("Plan Selection: Supply Stored Metadata for {name}")))?;
        if metadata.scope.as_deref() != Some(Scope::Root(&context.host.identity().backend_id).identifier()?.as_str()) {
            return Err(Error::Invalid(format!("Plan Selection: Choose a Root Upload for {name}")));
        }
        // Harmos Compares the Entire Reference With Its Immutable Publication.
        get::handle(context, FilesGetRequest { file: Some(file.clone()), at: None }).await?;
        if !field.media_types.is_empty()
            && !field.media_types.iter().any(|allowed| {
                allowed == &metadata.media_type
                    || allowed.strip_suffix("/*").is_some_and(|kind| {
                        metadata.media_type.split_once('/').is_some_and(|(actual, sub)| actual == kind && !sub.is_empty())
                    })
            })
        {
            return Err(Error::Invalid(format!("Plan Selection: Choose a Supported Media Type for {name}")));
        }
        input.source = FileSource::Uploaded as i32;
        file
    } else {
        input.source = FileSource::Default as i32;
        stored(context, plugin, literal(field)?).await?
    };
    input.sha256.clone_from(&file.sha256);
    input.size_bytes = file.length;
    input.media_type = file.metadata.as_ref().unwrap().media_type.clone();
    input.file = Some(file);
    Ok(())
}

pub(crate) fn invalid_name(name: &str) -> bool {
    name.trim().is_empty() || matches!(name, "." | "..") || name.contains(['/', '\\', ':', '\0'])
}

/* === Private Functions === */

fn literal(field: &Parameter) -> Result<&FileValue> {
    match field.expression.as_ref().and_then(|e| e.kind.as_ref()) {
        Some(parameter_expression::Kind::Literal(Value { kind: Some(value::Kind::File(input)) }))
            if !invalid_name(&input.name) && input.sha256.len() == 32 && input.file.is_none() =>
        {
            Ok(input)
        }
        _ => Err(Error::Invalid(format!("Read Default: Declare a File Default for {}", field.metadata.as_ref().unwrap().identifier))),
    }
}

async fn stored(context: &Context, plugin: &str, input: &FileValue) -> Result<FileReference> {
    let key = format!("content/input/{}", hex(&input.sha256));
    let _admission = context.inputs.admit(&key).await;
    let (saved, revision) = administration::message::<FileReference>(context, &key).await?;
    if !revision.is_empty() {
        if saved.length != input.size_bytes || saved.sha256 != input.sha256 {
            return Err(Error::Invalid(format!("Read Default: Correct the Declared Length and Digest of {}", input.name)));
        }
        return Ok(saved);
    }
    let plugins = context.host.plugins().await?;
    let declarations = plugins
        .iter()
        .find(|entry| entry.name == plugin)
        .and_then(|entry| entry.description.as_ref()?.declarations.as_ref())
        .ok_or_else(|| Error::Precondition(format!("Read Default: Connect Plugin {plugin}")))?;
    let section = declarations
        .sections
        .iter()
        .find(|s| s.r#type == SECTION)
        .ok_or_else(|| Error::Precondition(format!("Read Default: Register Files.Read on {plugin}")))?;
    let operation = FilesContribution::decode(section.payload.as_slice())?.read;
    if !declarations.operations.iter().any(|op| op.id == operation && op.visibility == harmos_protocol::model::Visibility::Protected as i32)
    {
        return Err(Error::Invalid(format!("Read Default: Declare {operation} on {plugin}")));
    }
    let metadata = FileMetadata {
        expected_length: Some(input.size_bytes),
        expected_sha256: Some(input.sha256.clone()),
        media_type: input.media_type.clone(),
        ..Default::default()
    };
    let bound = transfer::chunk_bytes(context).await? as u64;
    let mut production = transfer::Production::create(context, "Read Default", &Uuid::now_v7().to_string(), metadata).await?;
    let produced = async {
        let mut offset = 0;
        loop {
            let max_bytes = bound.min((input.size_bytes - offset).saturating_add(1));
            let request = FilesReadRequest {
                sha256: input.sha256.clone(),
                offset,
                max_bytes,
            };
            let reply = context
                .operations
                .call_encoded(&operation, request.encode_to_vec())
                .await
                .map_err(|source| Error::Native { action: "Read Default", source })?;
            let data = FilesReadResponse::decode(reply.as_slice())?.data;
            if data.is_empty() && offset == input.size_bytes {
                break;
            }
            if data.is_empty() || data.len() as u64 > max_bytes || data.len() as u64 > input.size_bytes - offset {
                return Err(Error::Invalid(format!("Read Default: Restore the Declared Bytes of {}", input.name)));
            }
            production.append(&data).await?;
            offset += data.len() as u64;
        }
        Ok(())
    }
    .await;
    let file = production.finish(produced).await?;
    administration::retain(context, &key, Scope::Root(&context.host.identity().backend_id).identifier()?, &file).await
}

/* === Tests === */

crate::native::unary!(FilesDefaultRequest, FilesDefaultResponse, context, "dokime.host.v1", "Files", "Default");
