/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Secret Storage

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeMap, BTreeSet};

// Third Party Imports
use base64::Engine;
use prost::Message;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

// Local Imports
use super::super::credentials::Vault;
use crate::{Error, Result, host::Context};
use dokime_protocol::model;
use harmos_protocol::host::PluginEntry;

use dokime_protocol::host::SecretArchive;
use dokime_protocol::host::SecretImportAction;
use dokime_protocol::host::SecretImportEntry;
use dokime_protocol::host::SecretImportPreview;
use dokime_protocol::host::SecretSnapshot;
use dokime_protocol::host::SecretSummary;
use dokime_protocol::host::SecretWritable;
use dokime_protocol::host::SecretsDeleteRequest;
use dokime_protocol::host::SecretsExportRequest;
use dokime_protocol::host::SecretsImportRequest;
use dokime_protocol::host::SecretsSetRequest;
use dokime_protocol::model::Metadata as ProtocolMetadata;
use dokime_storage::Store;
use dokime_storage::settings::{Reflected, Settings};

/* === Constants === */

/// The `settings.toml` Table Holding the Secret Catalog.
pub const KEY: &str = "secrets";
const CATALOG_ITEMS: usize = 1024;
const SECRET_BYTES: usize = 65536;
const DOCUMENT_BYTES: usize = 524288;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The Secret Names, Saved in `settings.toml`; Each Value Is the Vault Entry `secret:<identifier>`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Catalog {
    pub generation: u64,
    pub entries: Vec<Reflected<ProtocolMetadata>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    format_version: u8,
    entries: Vec<Transfer>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Transfer {
    metadata: Metadata,
    value: Zeroizing<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    identifier: String,
    label: String,
    description: Option<String>,
}

/* === Enums === */

pub(crate) enum Action {
    List,
    Lookup(String),
    Put(SecretsSetRequest),
    Remove(SecretsDeleteRequest),
    Export(SecretsExportRequest),
    Preview(Vec<u8>),
    Import(SecretsImportRequest),

    /// Store Declared Defaults Only Under Identifiers Secret Storage Lacks.
    Seed(Vec<(ProtocolMetadata, Zeroizing<String>)>),
}
pub(crate) enum Reply {
    Snapshot(SecretSnapshot),
    Lookup(SecretWritable, u64),
    Archive(SecretArchive),
    Preview(SecretImportPreview),
}

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// The Vault Entry Holding a Secret's Value.
pub fn vault_name(identifier: &str) -> String {
    format!("secret:{identifier}")
}

/// Removes Every Secret Value and the Catalog Naming Them.
pub fn remove_root_secrets(settings: &Settings, vault: &Vault) -> Result<()> {
    let catalog: Catalog = settings.get(KEY)?.unwrap_or_default();
    for metadata in &catalog.entries {
        vault.delete(&vault_name(&metadata.0.identifier)).map_err(|_| unavailable())?;
    }
    settings.delete(KEY)?;
    Ok(())
}

pub fn register_redactions(context: &Context) -> Result<()> {
    let catalog = catalog(&context.host.store())?;
    for metadata in &catalog.entries {
        lookup(context, &catalog, &metadata.0.identifier)?;
    }
    Ok(())
}

pub(crate) async fn perform(context: &Context, action: Action) -> Result<Reply> {
    let plugins = context.host.plugins().await?;
    let context = context.clone();
    // Own Secure Publication Through Cancellation and Serialize Readers with Writers.
    tokio::spawn(async move {
        let guard = context.administration.clone().lock_owned().await;
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            run(&context, action, &plugins)
        })
        .await
        .map_err(|cause| Error::Unavailable(format!("Operate Secret Storage: Join Its Protected Write: {cause}")))?
    })
    .await
    .map_err(|cause| Error::Unavailable(format!("Operate Secret Storage: Join Its Publication: {cause}")))?
}

/// The Catalog Generation a Write Must Name; Plugins, Which Never See Revisions, Write Against the Current One.
pub(crate) fn generation(store: &Store) -> Result<Vec<u8>> {
    Ok(catalog(store)?.generation.to_be_bytes().to_vec())
}

pub(crate) fn availability(store: &Store, identifier: &str) -> Result<bool> {
    Ok(catalog(store)?.find(identifier).is_some())
}

/* === Private Functions === */

impl Catalog {
    fn find(&self, identifier: &str) -> Option<&ProtocolMetadata> {
        self.entries.iter().map(|metadata| &metadata.0).find(|metadata| metadata.identifier == identifier)
    }
}

fn catalog(store: &Store) -> Result<Catalog> {
    Ok(store.host_settings().get(KEY)?.unwrap_or_default())
}

fn credential_read_error(error: keyring::Error) -> Error {
    match error {
        keyring::Error::NoEntry => Error::Unavailable(
            "Secret Storage: The Protected Value Is Missing; Restore the Credential Store or Set the Secret Again".into(),
        ),
        keyring::Error::BadEncoding(_) => {
            Error::Unavailable("Secret Storage: The Protected Value Cannot Be Decoded; Set the Secret Again".into())
        }
        _ => unavailable(),
    }
}

fn unavailable() -> Error {
    Error::Unavailable("Secret Storage Is Unavailable; Unlock the Operating System Credential Store and Retry".into())
}

fn invalid(message: &str) -> Error {
    Error::Invalid(format!("Secret Storage: {message}"))
}

fn identifier(value: &str) -> Result<()> {
    if value.is_empty()
        || value.len() > 128
        || matches!(value, "." | "..")
        || !value.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err(invalid("Use an Identifier of at Most 128 ASCII Letters, Digits, Dots, Underscores or Hyphens"));
    }
    Ok(())
}

fn metadata(value: &ProtocolMetadata) -> Result<()> {
    identifier(&value.identifier)?;
    if value.label.trim().is_empty()
        || value.label.len() > 256
        || value.label.contains('\0')
        || value.description.len() > 2048
        || value.description.contains('\0')
    {
        return Err(invalid("Supply a Nonempty Label up to 256 Bytes and Description up to 2048 Bytes Without NUL"));
    }
    Ok(())
}

fn value(value: &str) -> Result<()> {
    if value.is_empty() || value.len() > SECRET_BYTES || value.contains('\0') {
        return Err(invalid("Supply a Nonempty Secret up to 65536 Bytes Without NUL"));
    }
    Ok(())
}

fn vault(context: &Context) -> Vault {
    Vault::new(&context.host.credential_namespace(), &context.host.identity().backend_id)
}

fn lookup(context: &Context, catalog: &Catalog, id: &str) -> Result<Zeroizing<String>> {
    identifier(id)?;
    catalog.find(id).ok_or_else(|| invalid("Set the Named Secret Before Looking It Up"))?;
    let result = vault(context).get(&vault_name(id)).map_err(credential_read_error)?;
    value(&result)?;
    context.host.register_sensitive(&result)?;
    Ok(result)
}

fn snapshot(context: &Context, catalog: &Catalog, plugins: &[PluginEntry]) -> Result<SecretSnapshot> {
    let mut uses: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for plugin in plugins {
        let Some(description) = &plugin.description else {
            continue;
        };
        let Some(definition) = &description.declarations else {
            continue;
        };
        for section in &definition.sections {
            if section.r#type != "dokime.model.v1.SecretsDeclarations" {
                continue;
            }
            for setting in model::SecretsDeclarations::decode(section.payload.as_slice())?.secrets {
                if let Some(metadata) = setting.metadata {
                    uses.entry(metadata.identifier).or_default().insert(plugin.name.clone());
                }
            }
        }
    }
    let identity = context.host.identity();
    Ok(SecretSnapshot {
        host_id: identity.backend_id,
        host_label: identity.display_name,
        generation: catalog.generation,
        entries: catalog
            .entries
            .iter()
            .map(|metadata| SecretSummary {
                metadata: Some(metadata.0.clone()),
                known_uses: uses.remove(&metadata.0.identifier).unwrap_or_default().into_iter().collect(),
            })
            .collect(),
        cleanup_pending: false,
    })
}

fn decode(data: &[u8]) -> Result<Document> {
    if data.len() > DOCUMENT_BYTES.div_ceil(3) * 4 {
        return Err(invalid("Choose a Secret File Within the Transfer Limit"));
    }
    let bytes =
        Zeroizing::new(base64::engine::general_purpose::STANDARD.decode(data).map_err(|_| invalid("Choose a Valid Base64 Secret File"))?);
    if bytes.len() > DOCUMENT_BYTES {
        return Err(invalid("Choose a Secret File Within the Transfer Limit"));
    }
    let document: Document = serde_json::from_slice(&bytes).map_err(|_| invalid("Choose a Valid v1 Secret File"))?;
    if document.format_version != 1 || document.entries.is_empty() || document.entries.len() > CATALOG_ITEMS {
        return Err(invalid("Choose a Nonempty v1 Secret File Within the Entry Limit"));
    }
    let mut identifiers = BTreeSet::new();
    for item in &document.entries {
        let converted = ProtocolMetadata {
            identifier: item.metadata.identifier.clone(),
            label: item.metadata.label.clone(),
            description: item.metadata.description.clone().unwrap_or_default(),
            ..Default::default()
        };
        metadata(&converted)?;
        value(&item.value)?;
        if !identifiers.insert(&item.metadata.identifier) {
            return Err(invalid("Remove Duplicate Identifiers from the Secret File"));
        }
    }
    Ok(document)
}
fn run(context: &Context, action: Action, plugins: &[PluginEntry]) -> Result<Reply> {
    let store = context.host.store();
    let saved: Option<Catalog> = store.host_settings().get(KEY)?;
    let previous = saved.clone().unwrap_or_default();
    let (changes, removed, generation) = match action {
        Action::List => return Ok(Reply::Snapshot(snapshot(context, &previous, plugins)?)),
        Action::Lookup(id) => {
            return Ok(Reply::Lookup(
                SecretWritable {
                    metadata: previous.find(&id).cloned(),
                    value: Some(lookup(context, &previous, &id)?.to_string()),
                },
                previous.generation,
            ));
        }
        Action::Put(request) => {
            let generation = u64::from_be_bytes(
                request.expected_revision.as_slice().try_into().map_err(|_| invalid("Use the Revision from Get Secret"))?,
            );
            let value = request.value.ok_or_else(|| invalid("Supply the Whole Secret Value"))?;
            let metadata = value.metadata.ok_or_else(|| invalid("Supply Secret Metadata"))?;
            if metadata.identifier != request.name {
                return Err(invalid("Keep the Secret Name and Metadata Identifier Consistent"));
            }
            (vec![(metadata, value.value.map(Zeroizing::new))], Vec::new(), generation)
        }
        Action::Remove(request) => {
            let generation = u64::from_be_bytes(
                request.expected_revision.as_slice().try_into().map_err(|_| invalid("Use the Revision from Get Secret"))?,
            );
            (Vec::new(), request.names, generation)
        }
        Action::Export(request) => {
            if request.generation != previous.generation {
                return Err(invalid("Refresh the Secret Catalog Before Exporting"));
            }
            if request.names.is_empty() || request.names.len() > CATALOG_ITEMS {
                return Err(invalid("Select a Nonempty Set Within the Entry Limit"));
            }
            let mut unique = BTreeSet::new();
            let mut entries = Vec::new();
            for id in request.names {
                if !unique.insert(id.clone()) {
                    return Err(invalid("Select Each Identifier Only Once"));
                }
                let secret = lookup(context, &previous, &id)?;
                let metadata = previous.find(&id).expect("looked up secret");
                entries.push(Transfer {
                    metadata: Metadata {
                        identifier: id,
                        label: metadata.label.clone(),
                        description: (!metadata.description.is_empty()).then(|| metadata.description.clone()),
                    },
                    value: secret,
                });
            }
            let document = Document { format_version: 1, entries };
            let bytes =
                Zeroizing::new(serde_json::to_vec(&document).map_err(|_| invalid("Reduce the Secret Selection to the Transfer Limit"))?);
            if bytes.len() > DOCUMENT_BYTES {
                return Err(invalid("Reduce the Secret Selection to the Transfer Limit"));
            }
            return Ok(Reply::Archive(SecretArchive {
                data: base64::engine::general_purpose::STANDARD.encode(&*bytes).into_bytes(),
            }));
        }
        Action::Preview(data) => {
            let document = decode(&data)?;
            let identity = context.host.identity();
            return Ok(Reply::Preview(SecretImportPreview {
                host_id: identity.backend_id,
                host_label: identity.display_name,
                generation: previous.generation,
                entries: document
                    .entries
                    .into_iter()
                    .map(|item| SecretImportEntry {
                        exists: previous.find(&item.metadata.identifier).is_some(),
                        metadata: Some(ProtocolMetadata {
                            identifier: item.metadata.identifier,
                            label: item.metadata.label,
                            description: item.metadata.description.unwrap_or_default(),
                            ..Default::default()
                        }),
                    })
                    .collect(),
            }));
        }
        Action::Import(request) => {
            let document = decode(&request.data)?;
            if request.choices.len() != document.entries.len() {
                return Err(invalid("Choose Replace or Skip for Every Imported Identifier"));
            }
            let mut choices = BTreeMap::new();
            for choice in request.choices {
                if !matches!(SecretImportAction::try_from(choice.action), Ok(SecretImportAction::Replace | SecretImportAction::Skip))
                    || choices.insert(choice.identifier, choice.action).is_some()
                {
                    return Err(invalid("Choose Replace or Skip Exactly Once per Identifier"));
                }
            }
            let mut changes = Vec::new();
            for item in document.entries {
                let action = choices.remove(&item.metadata.identifier).ok_or_else(|| invalid("Match Every Choice to the Imported File"))?;
                if action == SecretImportAction::Skip as i32 {
                    continue;
                }
                changes.push((
                    ProtocolMetadata {
                        identifier: item.metadata.identifier,
                        label: item.metadata.label,
                        description: item.metadata.description.unwrap_or_default(),
                        ..Default::default()
                    },
                    Some(item.value),
                ));
            }
            (changes, Vec::new(), request.generation)
        }
        Action::Seed(defaults) => {
            let mut changes = Vec::new();
            for (declared, default) in defaults {
                if previous.find(&declared.identifier).is_some() {
                    continue;
                }
                if let Err(error) = metadata(&declared).and_then(|()| value(&default)) {
                    tracing::warn!(identifier = %declared.identifier, %error, "Seed Secret Default: Skipped Its Declaration");
                    continue;
                }
                changes.push((declared, Some(default)));
            }
            if changes.is_empty() {
                return Ok(Reply::Snapshot(snapshot(context, &previous, plugins)?));
            }
            (changes, Vec::new(), previous.generation)
        }
    };
    if generation != previous.generation {
        return Err(Error::Conflict("Secret Storage: Refresh the Secret Catalog Before Saving This Change".into()));
    }
    let mut next = previous.clone();
    let mut touched = BTreeSet::new();
    let mut staged = Vec::new();
    for (metadata_value, secret) in changes {
        metadata(&metadata_value)?;
        if !touched.insert(metadata_value.identifier.clone()) {
            return Err(invalid("Select Each Identifier Only Once"));
        }
        match &secret {
            Some(secret) => {
                value(secret)?;
                context.host.register_sensitive(secret)?;
            }
            None if previous.find(&metadata_value.identifier).is_none() => return Err(invalid("Supply a Value for a New Secret")),
            None => {}
        }
        next.entries.retain(|metadata| metadata.0.identifier != metadata_value.identifier);
        if let Some(secret) = secret {
            staged.push((metadata_value.identifier.clone(), secret));
        }
        next.entries.push(Reflected(metadata_value));
    }
    for id in &removed {
        identifier(id)?;
        if !touched.insert(id.clone()) {
            return Err(invalid("Select Each Identifier Only Once"));
        }
        next.entries.retain(|metadata| &metadata.0.identifier != id);
    }
    if next.entries.len() > CATALOG_ITEMS {
        return Err(invalid("Remove Secrets Before Exceeding the Entry Limit"));
    }
    next.entries.sort_by(|left, right| left.0.identifier.cmp(&right.0.identifier));
    if next == previous {
        return Ok(Reply::Snapshot(snapshot(context, &previous, plugins)?));
    }
    next.generation =
        previous.generation.checked_add(1).ok_or_else(|| invalid("Back Up Secret Storage Before Resetting an Exhausted Generation"))?;
    let vault = vault(context);
    // A Removed Value Leaves Before Its Catalog Entry, So a Failure Leaves Both in Place.
    for id in &removed {
        vault.delete(&vault_name(id)).map_err(|_| unavailable())?;
    }
    // A Written Value Precedes Its Catalog Entry; a New Value Whose Entry Is Refused Is Removed Again.
    let added = |id: &str| previous.find(id).is_none();
    for (index, (id, secret)) in staged.iter().enumerate() {
        if vault.set(&vault_name(id), secret).is_err() {
            for (id, _) in staged[..=index].iter().filter(|(id, _)| added(id)) {
                let _ = vault.delete(&vault_name(id));
            }
            return Err(unavailable());
        }
    }
    if !store.host_settings().compare(KEY, saved.as_ref(), &next)? {
        for (id, _) in staged.iter().filter(|(id, _)| added(id)) {
            let _ = vault.delete(&vault_name(id));
        }
        return Err(Error::Conflict("Secret Storage: Refresh the Secret Catalog Before Saving This Change".into()));
    }
    Ok(Reply::Snapshot(snapshot(context, &next, plugins)?))
}

/* === Tests === */
