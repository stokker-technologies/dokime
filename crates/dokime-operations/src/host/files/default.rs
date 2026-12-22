/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// File Parameters

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;

// Third Party Imports
use harmos_protocol::model::{FileMetadata, FileReference};
use prost::Message;
use uuid::Uuid;

// Local Imports
use super::{get, transfer};
use crate::host::{Context, storage::administration, views::hex};
use crate::{Error, Result};
use dokime_protocol::host::{FilesDefaultRequest, FilesDefaultResponse, RegisteredSelection};
use dokime_protocol::model::{
    FileSource, FileValue, FilesContribution, Parameter, TestCaseTemplate, Value, ValueType, parameter_expression, value,
};
use dokime_protocol::model::{Origin, origin};
use dokime_protocol::plugin::{FilesReadRequest, FilesReadResponse};
use dokime_storage::persisted::Scope;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Files/Default";
const SECTION: &str = "dokime.model.v1.FilesContribution";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

pub(crate) enum Inputs<'a> {
    Selection(&'a RegisteredSelection),
    Origin,
    Frozen,
}

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: FilesDefaultRequest) -> Result<FilesDefaultResponse> {
    let suites = crate::host::catalog_inventory::suites(&context.host.plugins().await?)?;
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
    let input = literal(field)?;
    let file = retain(context, &input.sha256, input.size_bytes, fetch(context, plugin, input)).await?;
    Ok(FilesDefaultResponse { file: Some(file) })
}

/// Resolve Client Choices Against the Declaration. Frozen Cases Already Carry Host-Assigned Provenance.
pub(crate) async fn resolve(
    context: &Context, template: &TestCaseTemplate, parameters: &mut HashMap<String, Value>, inputs: Inputs<'_>,
) -> Result<()> {
    for (name, value) in parameters.iter() {
        if matches!(value.kind, Some(value::Kind::File(_)))
            && !template
                .parameters
                .iter()
                .any(|field| field.r#type == ValueType::File as i32 && field.metadata.as_ref().is_some_and(|m| m.identifier == *name))
        {
            return Err(Error::Invalid(format!("Plan Selection: Declare File Parameter {name}")));
        }
    }
    for field in template.parameters.iter().filter(|p| p.r#type == ValueType::File as i32) {
        let name = &field.metadata.as_ref().ok_or_else(|| Error::Invalid("Plan Selection: Name Each File Parameter".into()))?.identifier;
        if !parameters.contains_key(name) {
            if field.expression.is_some() && !matches!(inputs, Inputs::Frozen) {
                parameters.insert(
                    name.clone(),
                    Value {
                        kind: Some(value::Kind::File(literal(field)?.clone())),
                    },
                );
            } else if field.required {
                return Err(Error::Invalid(format!("Plan Selection: Supply Required Parameter {name}")));
            } else {
                continue;
            }
        }
        let Some(value::Kind::File(input)) = parameters.get_mut(name).and_then(|value| value.kind.as_mut()) else {
            return Err(Error::Invalid(format!("Plan Selection: Supply a File for {name}")));
        };
        if invalid_name(&input.name) || invalid_name(name) {
            return Err(Error::Invalid(format!("Plan Selection: Supply a File Name Without Folders for {name}")));
        }
        let default = match inputs {
            Inputs::Selection(selection) => !selection.parameters.iter().any(|entry| entry.key == *name),
            Inputs::Origin => input.file.is_none() || input.source() == FileSource::Default,
            Inputs::Frozen => {
                local(context, name, input).await?;
                if input.source() == FileSource::Uploaded {
                    check_media(field, name, &input.media_type)?;
                }
                continue;
            }
        };
        if default {
            let declared = literal(field)?;
            let saved = lookup(context, &declared.sha256).await?;
            if input.file.is_some() && (input.file != saved || input.sha256 != declared.sha256) {
                return Err(Error::Invalid(format!("Plan Selection: Use the Declared Default or Select an Upload for {name}")));
            }
            *input = FileValue {
                source: FileSource::Default as i32,
                file: saved,
                ..declared.clone()
            };
        } else {
            let file = input.file.as_ref().ok_or_else(|| Error::Invalid(format!("Plan Selection: Publish an Upload for {name}")))?;
            let metadata =
                file.metadata.as_ref().ok_or_else(|| Error::Invalid(format!("Plan Selection: Supply Stored Metadata for {name}")))?;
            if metadata.scope.as_deref() != Some(Scope::Root(&context.host.identity().backend_id).identifier()?.as_str()) {
                return Err(Error::Invalid(format!("Plan Selection: Choose a Root Upload for {name}")));
            }
            get::verify(context, file, None).await?;
            check_media(field, name, &metadata.media_type)?;
            input.source = FileSource::Uploaded as i32;
            input.sha256.clone_from(&file.sha256);
            input.size_bytes = file.length;
            input.media_type.clone_from(&metadata.media_type);
        }
    }
    Ok(())
}

pub(crate) fn key(digest: &[u8]) -> String {
    format!("content/input/{}", hex(digest))
}

pub(crate) async fn lookup(context: &Context, digest: &[u8]) -> Result<Option<FileReference>> {
    let (file, revision) = administration::message::<FileReference>(context, &key(digest)).await?;
    Ok((!revision.is_empty()).then_some(file))
}

/// Keep Synchronized Plans and Imported Evidence Intact. Resolve Their References on This Host Before Use.
pub(crate) async fn localize(context: &Context, origin: Option<&mut Origin>) -> Result<()> {
    let Some(origin::Kind::PluginRun(run)) = origin.and_then(|origin| origin.kind.as_mut()) else { return Ok(()) };
    if let Some(case) = &mut run.test_case {
        for (name, value) in &mut case.parameters {
            if let Some(value::Kind::File(input)) = &mut value.kind {
                local(context, name, input).await?;
            }
        }
    }
    Ok(())
}

async fn local(context: &Context, name: &str, input: &mut FileValue) -> Result<()> {
    let saved = lookup(context, &input.sha256).await?;
    input.file = Some(local_file(name, input, saved)?);
    Ok(())
}

fn local_file(name: &str, input: &FileValue, saved: Option<FileReference>) -> Result<FileReference> {
    saved.filter(|file| file.length == input.size_bytes && file.sha256 == input.sha256).ok_or_else(|| {
        Error::Precondition(format!("Resolve File Parameter {name}: Import Its Evidence or Register the Same File on This Host"))
    })
}

/// Registration Rechecks Uploads Under the Same Lock as Deletion, Then Freezes the Canonical Reference.
pub(crate) async fn register(context: &Context, plugin: &str, input: &mut FileValue) -> Result<()> {
    if let Some(file) = &input.file {
        get::verify(context, file, None).await?;
    }
    input.file = Some(
        retain(context, &input.sha256, input.size_bytes, async {
            match &input.file {
                Some(file) => Ok(file.clone()),
                None => fetch(context, plugin, input).await,
            }
        })
        .await?,
    );
    Ok(())
}

pub(crate) async fn retain(
    context: &Context, digest: &[u8], size: u64, publish: impl Future<Output = Result<FileReference>>,
) -> Result<FileReference> {
    let key = key(digest);
    let _admission = context.inputs.admit(&key).await;
    if let Some(saved) = lookup(context, digest).await? {
        if saved.length != size || saved.sha256 != digest {
            return Err(Error::Invalid("Retain Input: Correct the Declared Length and Digest".into()));
        }
        return Ok(saved);
    }
    let file = publish.await?;
    administration::retain(context, &key, Scope::Root(&context.host.identity().backend_id).identifier()?, &file).await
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

fn check_media(field: &Parameter, name: &str, media_type: &str) -> Result<()> {
    if !field.media_types.is_empty()
        && !field.media_types.iter().any(|allowed| {
            allowed == media_type
                || allowed
                    .strip_suffix("/*")
                    .is_some_and(|kind| media_type.split_once('/').is_some_and(|(actual, sub)| actual == kind && !sub.is_empty()))
        })
    {
        return Err(Error::Invalid(format!("Plan Selection: Choose a Supported Media Type for {name}")));
    }
    Ok(())
}

async fn fetch(context: &Context, plugin: &str, input: &FileValue) -> Result<FileReference> {
    let plugins = context.host.plugins().await?;
    let entry = plugins.iter().find(|entry| entry.name == plugin);
    let label = entry.map_or_else(|| "Its Plugin".into(), dokime_protocol::model::plugin_label);
    let declarations = entry
        .and_then(|entry| entry.description.as_ref()?.declarations.as_ref())
        .ok_or_else(|| Error::Precondition(format!("Read Default: Connect {label}, Which Declares the File")))?;
    let section = declarations
        .sections
        .iter()
        .find(|s| s.r#type == SECTION)
        .ok_or_else(|| Error::Precondition(format!("Read Default: Register Files.Read on {label}")))?;
    let operation = FilesContribution::decode(section.payload.as_slice())?.read;
    if !declarations.operations.iter().any(|op| op.id == operation && op.visibility == harmos_protocol::model::Visibility::Protected as i32)
    {
        return Err(Error::Invalid(format!("Read Default: Declare the Files.Read Operation of {label} as Protected")));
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
    production.finish(produced).await
}

/* === Tests === */

crate::native::unary!(FilesDefaultRequest, FilesDefaultResponse, context, "dokime.host.v1", "Files", "Default");

#[cfg(test)]
mod tests {
    use super::{FileReference, FileValue, local_file};

    #[test]
    fn synchronized_cases_require_matching_local_bytes() {
        let input = FileValue {
            sha256: vec![1; 32],
            size_bytes: 42,
            ..Default::default()
        };
        let error = local_file("project", &input, None).unwrap_err().to_string();
        assert!(error.contains("project") && error.contains("Import"), "{error}");
        let mut file = FileReference {
            sha256: input.sha256.clone(),
            ..Default::default()
        };
        assert!(local_file("project", &input, Some(file.clone())).is_err());
        file.length = input.size_bytes;
        assert_eq!(local_file("project", &input, Some(file.clone())).unwrap(), file);
    }
}
