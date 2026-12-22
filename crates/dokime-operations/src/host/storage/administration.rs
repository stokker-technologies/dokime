/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Native Administration Objects

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{fmt::Display, num::NonZeroUsize};

// Third Party Imports
use arrow_array::{Array, BinaryArray, StringArray, StructArray};
use harmos_operations::storage::{ColumnKind, ColumnPredicate, ColumnSelection, ColumnSource, ListColumnRows, ListColumnRowsRequest};
use harmos_operations::storage::{GetObject, GetObjectRequest, SchemaInput, SetObject, SetObjectRequest, set_object_response::Outcome};
use harmos_operations::storage::{ListRows, ListRowsRequest, ObjectVersionToken, RowOutput};
use harmos_protocol::model::{PageRequest, Position};
use harmos_protocol::model::{ReadCut, Receipt};
use harmos_query::arrow::ArrowBatch;
use harmos_runtime::Identifier;
use harmos_runtime::storage::query::{ObjectSelection, ObjectVersions, Source};
use harmos_runtime::storage::{ObjectDefinition, ReadLimits, StorageCursor, StoredObject, writes::convert};
use prost::Message;
use uuid::Uuid;

// Local Imports
use crate::host::Context;
use crate::host::files::transfer;
use crate::{Error, Result};
use dokime_storage::persisted::{Administration, catalog};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub struct Snapshot {
    pub payload: Vec<u8>,
    pub revision: Vec<u8>,
    pub resolved_at: Option<ReadCut>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn read(context: &Context, key: &str, initial: &[u8], at: Option<ReadCut>) -> Result<Snapshot> {
    let (value, revision, resolved_at) = get_object::<Administration>(context, key, at).await?;
    Ok(Snapshot {
        payload: value.map_or_else(|| initial.to_vec(), |value| value.payload),
        revision,
        resolved_at,
    })
}
/// One Native Object, Its Revision (Empty When Absent) and the Cut It Was Read At.
pub(crate) async fn get_object<O: StoredObject>(
    context: &Context, key: &str, at: Option<ReadCut>,
) -> Result<(Option<O>, Vec<u8>, Option<ReadCut>)> {
    let definition = ObjectDefinition::of::<O>();
    let schema = definition.schema().map_err(|cause| invalid("Get Administration", cause))?;
    let request = GetObjectRequest {
        schema: Some(schema),
        item: key.into(),
        at,
    };
    let response = context.storage::<GetObject>(request).await?;
    let value = response
        .value
        .map(|value| catalog().decode::<O>(&value, bound(context)?).map_err(|cause| invalid("Get Administration", cause)))
        .transpose()?;
    Ok((value, response.revision, response.resolved_at))
}
pub async fn replace(
    context: &Context, key: &str, scope: Identifier, expected: Vec<u8>, request_id: &str, payload: Vec<u8>,
) -> Result<(Snapshot, Receipt)> {
    let value = Administration { key: key.into(), scope, payload };
    let (value, revision, receipt) = set_object(context, key, &value, expected, request_id).await?;
    Ok((
        Snapshot {
            payload: value.payload,
            revision,
            resolved_at: None,
        },
        receipt,
    ))
}
/// Replace One Native Object at Its Expected Revision (Empty Creates It), Idempotently Under the Request.
pub(crate) async fn set_object<O: StoredObject>(
    context: &Context, key: &str, value: &O, expected: Vec<u8>, request_id: &str,
) -> Result<(O, Vec<u8>, Receipt)> {
    let value = catalog().encode(value, bound(context)?).map_err(|cause| invalid("Set Administration", cause))?;
    let definition = ObjectDefinition::of::<O>();
    let graph = definition.graph(&Default::default()).map_err(|cause| invalid("Set Administration", cause))?;
    let mutation = transfer::mutation(context, key, request_id).await?;
    let request = SetObjectRequest {
        mutation: Some(mutation),
        create_if_absent: expected.is_empty(),
        expected_revision: expected,
        schema: Some(SchemaInput {
            key: Some(value.schema.clone()),
            graph: Some(graph),
        }),
        value: Some(value),
    };
    let response = context.storage::<SetObject>(request).await?;
    match response.outcome {
        Some(Outcome::Applied(applied)) => {
            let value = applied.value.ok_or_else(|| Error::Precondition("Set Administration: Return the Durable Value".into()))?;
            let receipt = applied.receipt.ok_or_else(|| Error::Precondition("Set Administration: Return Its Original Receipt".into()))?;
            let value = catalog().decode::<O>(&value, bound(context)?).map_err(|cause| invalid("Set Administration", cause))?;
            Ok((value, applied.revision, receipt))
        }
        Some(Outcome::Conflict(_)) => Err(Error::Conflict("Set Administration: Refresh Its Revision Before Saving".into())),
        None => {
            tracing::warn!(key, "Set Administration: Mutation Outcome Missing");
            Err(Error::Precondition("Set Administration: Return the Mutation Outcome".into()))
        }
    }
}
/// Every Native Object of One Shape, at Its Latest Revision, Decoded Page by Page at One Cut.
pub(crate) async fn objects<O: StoredObject>(context: &Context) -> Result<Vec<O>> {
    let definition = ObjectDefinition::of::<O>();
    let schema = definition.schema().map_err(|cause| invalid("List Objects", cause))?;
    let graph = definition.graph(&Default::default()).map_err(|cause| invalid("List Objects", cause))?;
    let mut at = None;
    let mut token = String::new();
    let mut values = Vec::new();
    loop {
        let request = ListRowsRequest {
            source: Some(Source::Objects(ObjectSelection {
                schema: Some(schema.clone()),
                key: None,
                versions: ObjectVersions::Latest,
                any_revision: false,
            })),
            merge: None,
            at,
            transforms: Vec::new(),
            page: Some(PageRequest {
                page_size: context.settings.page_items as u32,
                page_token: token,
                ..Default::default()
            }),
        };
        let response = context.storage::<ListRows>(request).await?;
        for row in &response.rows {
            let RowOutput::Batch(data) = row else { continue };
            let batch = ArrowBatch::from_ipc(data.clone()).map_err(|cause| invalid("List Objects", cause))?;
            let payload = batch
                .as_record_batch()
                .column_by_name("payload")
                .and_then(|column| column.as_any().downcast_ref::<StructArray>())
                .ok_or_else(|| Error::Precondition("List Objects: Restore Their Typed Payload Columns".into()))?;
            for payload in convert::encode_payloads(&graph, payload, bound(context)?).map_err(|cause| invalid("List Objects", cause))? {
                values.push(O::decode(&payload).map_err(|cause| invalid("List Objects", cause))?);
            }
        }
        at = response.resolved_at;
        token = response.next_page_token;
        if token.is_empty() {
            return Ok(values);
        }
    }
}
/// The Version Token a Native Object Revision Names, So a Mutation Can Expect It.
pub(crate) fn token(revision: &[u8], bytes: NonZeroUsize) -> Result<ObjectVersionToken> {
    if revision.len() > bytes.get() {
        return Err(Error::Bound("Read Object: Keep the Native Revision Within the Message Bound".into()));
    }
    let position = Position::decode(revision)?;
    if position.sequence == 0 || position.encode_to_vec() != revision {
        return Err(Error::Precondition("Read Object: Return Its Original Nonzero Object Revision".into()));
    }
    let position: StorageCursor = position.try_into().map_err(|cause| invalid("Read Object", cause))?;
    Ok(ObjectVersionToken::new(position))
}
pub async fn scan(context: &Context, prefix: &str, at: Option<ReadCut>) -> Result<(Vec<Administration>, Option<ReadCut>)> {
    let schema = ObjectDefinition::of::<Administration>().schema().map_err(|cause| invalid("List Administration", cause))?;
    let mut at = at;
    let mut token = String::new();
    let mut entries = Vec::new();
    loop {
        let response = context
            .storage::<ListColumnRows>(ListColumnRowsRequest {
                selection: Some(ColumnSelection {
                    source: Some(ColumnSource {
                        kind: ColumnKind::Objects,
                        schema: schema.clone(),
                    }),
                    columns: vec!["payload.key".into(), "_storage.scope".into(), "payload.payload".into()],
                    predicate: Some(ColumnPredicate {
                        column: "_storage.item".into(),
                        lower: None,
                        upper: None,
                        prefix: Some(prefix.into()),
                    }),
                    time: None,
                    start: 0,
                    work: Some(ReadLimits {
                        rows: NonZeroUsize::new(context.settings.page_items).unwrap(),
                        bytes: bound(context)?,
                    }),
                }),
                at: at.clone(),
                page: Some(PageRequest {
                    page_size: context.settings.page_items as u32,
                    page_token: token,
                    ..Default::default()
                }),
            })
            .await?;
        at = response.resolved_at;
        if let Some(page) = response.page {
            let batch = ArrowBatch::from_ipc(page.batch.data).map_err(|source| invalid("List Administration", source))?;
            let batch = batch.as_record_batch();
            let keys = batch
                .column_by_name("payload.key")
                .and_then(|column| column.as_any().downcast_ref::<StringArray>())
                .ok_or_else(|| Error::Precondition("List Administration: Restore Its Key Column".into()))?;
            let values = batch
                .column_by_name("payload.payload")
                .and_then(|column| column.as_any().downcast_ref::<BinaryArray>())
                .ok_or_else(|| Error::Precondition("List Administration: Restore Its Value Column".into()))?;
            let scopes = batch
                .column_by_name("_storage.scope")
                .and_then(|column| column.as_any().downcast_ref::<StringArray>())
                .ok_or_else(|| Error::Precondition("List Administration: Restore Its Scope Column".into()))?;
            for index in 0..keys.len() {
                if keys.is_null(index) || scopes.is_null(index) || values.is_null(index) {
                    return Err(Error::Precondition("List Administration: Restore Its Complete Object".into()));
                }
                entries.push(Administration {
                    key: keys.value(index).into(),
                    scope: Identifier::new(scopes.value(index)).map_err(|cause| invalid("List Administration", cause))?,
                    payload: values.value(index).to_vec(),
                });
            }
        }
        token = response.next_page_token;
        if token.is_empty() {
            break;
        }
    }
    entries.sort_by(|left, right| left.key.cmp(&right.key));
    Ok((entries, at))
}
pub async fn message<T: Message + Default>(context: &Context, key: &str) -> Result<(T, Vec<u8>)> {
    let initial = T::default().encode_to_vec();
    let snapshot = read(context, key, &initial, None).await?;
    Ok((T::decode(snapshot.payload.as_slice())?, snapshot.revision))
}

/// Retain an Immutable Product Value, Returning the First Published Value on a Race.
pub async fn retain<T: Message + Default>(context: &Context, key: &str, scope: Identifier, value: &T) -> Result<T> {
    let (saved, revision) = message::<T>(context, key).await?;
    if !revision.is_empty() {
        return Ok(saved);
    }
    let request_id = Uuid::now_v7().to_string();
    let payload = value.encode_to_vec();
    match replace(context, key, scope, Vec::new(), &request_id, payload).await {
        Ok((saved, _)) => Ok(T::decode(saved.payload.as_slice())?),
        Err(Error::Conflict(_)) => {
            let (saved, revision) = message::<T>(context, key).await?;
            if revision.is_empty() {
                tracing::warn!(key, "Retain Administration: Published Value Missing");
                return Err(Error::Precondition("Retain Administration: Restore Its Published Value".into()));
            }
            Ok(saved)
        }
        Err(source) => Err(source),
    }
}

/* === Private Functions === */

fn bound(context: &Context) -> Result<NonZeroUsize> {
    NonZeroUsize::new(context.settings.message_bytes).ok_or_else(|| Error::Bound("Access Administration: Configure a Message Bound".into()))
}
fn invalid(action: &str, cause: impl Display) -> Error {
    Error::Invalid(format!("{action}: {cause}"))
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{Administration, catalog};
    use dokime_storage::persisted::Scope;
    use std::num::NonZeroUsize;
    #[test]
    fn native_envelope_preserves_protobuf_bytes_and_distinct_object_keys() {
        let bound = NonZeroUsize::new(4096).unwrap();
        let original = Administration {
            key: "preferences".into(),
            scope: Scope::Root("backend").identifier().unwrap(),
            payload: vec![8, 1, 18, 2, 255, 0],
        };
        let encoded = catalog().encode(&original, bound).unwrap();
        let other = catalog()
            .encode(
                &Administration {
                    key: "sources".into(),
                    scope: original.scope.clone(),
                    payload: original.payload.clone(),
                },
                bound,
            )
            .unwrap();
        assert_eq!(encoded.item.as_str(), original.key);
        assert_ne!(encoded.item, other.item);
        assert_eq!(catalog().decode::<Administration>(&encoded, bound).unwrap(), original);
    }
}
