/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Stream Samples in Harmos Storage: Each Execution Stream's Registered Schema, Sample Columns Shaped for It, and
// Stored Chunks Read Back in Dokime's Sample Layout.

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::num::NonZeroU32;
use std::sync::Arc;

// Third Party Imports
use arrow_array::cast::AsArray;
use arrow_array::types::{Float32Type, Float64Type, Int32Type, Int64Type, UInt32Type, UInt64Type};
use arrow_array::{Array, ArrayRef, Int64Array, ListArray, RecordBatch, StructArray, new_null_array};
use arrow_schema::{DataType, Field, FieldRef, Fields};
use harmos_query::columnar::{ColumnKind, ColumnSource};
use harmos_storage::{Identifier, PayloadEncoding, SchemaKey};

// Local Imports
use super::codec::Codec;
use crate::{Error, Result};

/* === Constants === */

/// Every Execution Stream's Schema Identifier Starts Here, So the Backend Knows Which Chunks Hold Samples.
pub(crate) const PREFIX: &str = "dokime.stream/";

/// The Metadata Columns Every Sample Read Selects From a Stored Chunk.
pub(crate) const METADATA: [&str; 3] = ["position", "sequence", "source_time"];

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// The Registered Schema of One Stream's Row: Streams Sharing a Row Still Keep Separate Files.
pub(crate) fn key(stream: &str, codec: &Codec) -> Result<SchemaKey> {
    let digest = codec.digest[..8].iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    Ok(SchemaKey {
        id: Identifier::new(format!("{PREFIX}{stream}/{digest}")).map_err(|_| Error::Data("name streams with storage identifiers"))?,
        version: NonZeroU32::MIN,
        payload_encoding: PayloadEncoding::PostcardV1,
    })
}

/// The Backend's Column Source of One Stream Schema, as Its Chunk Catalog Names It.
pub(crate) fn source(key: &SchemaKey) -> Result<String> {
    Ok(serde_json::to_string(&ColumnSource {
        kind: ColumnKind::Stream,
        schema: key.clone(),
    })?)
}

/// A Projected Stream Page in Dokime's Sample Layout: Positions, Sequences and Source Times, Then the Selected Values
/// Widened to 64 Bits.
///
/// Storage keeps no separate receipt time, so a sample's receipt time is its source time.
pub(crate) fn adapt(batch: &RecordBatch, keys: &[String]) -> Result<RecordBatch> {
    let column = |name: &str| batch.column_by_name(name).ok_or(Error::Corrupt("stored sample columns missing"));
    let times: ArrayRef = Arc::new(Int64Array::new(
        column("source_time")?
            .as_primitive_opt::<arrow_array::types::TimestampNanosecondType>()
            .ok_or(Error::Corrupt("stored sample time differs"))?
            .values()
            .clone(),
        None,
    ));
    let metadata = StructArray::from(vec![
        (Arc::new(Field::new("position", DataType::UInt64, false)), column("position")?.clone()),
        (Arc::new(Field::new("source_ns", DataType::Int64, false)), times.clone()),
        (Arc::new(Field::new("receipt_ns", DataType::Int64, false)), times),
        (Arc::new(Field::new("sequence", DataType::UInt64, false)), column("sequence")?.clone()),
    ]);
    let values = keys.iter().map(|key| Ok((key.as_str(), widen(column(&format!("values.{key}"))?)?))).collect::<Result<Vec<_>>>()?;
    let values: ArrayRef = if values.is_empty() {
        Arc::new(StructArray::new_empty_fields(batch.num_rows(), None))
    } else {
        let fields = values.iter().map(|(name, array)| Arc::new(Field::new(*name, array.data_type().clone(), true))).collect::<Fields>();
        Arc::new(StructArray::try_new(fields, values.into_iter().map(|(_, array)| array).collect(), None)?)
    };
    Ok(RecordBatch::try_from_iter(vec![("_storage", Arc::new(metadata) as ArrayRef), ("values", values)])?)
}

/// A Stored Chunk, Nested as Storage Keeps It, in Dokime's Sample Layout.
pub(crate) fn adapt_chunk(batch: &RecordBatch) -> Result<RecordBatch> {
    let [storage, payload] = batch.columns() else {
        return Err(Error::Corrupt("stored sample roots differ"));
    };
    let storage = storage.as_struct_opt().ok_or(Error::Corrupt("stored sample metadata differs"))?;
    let payload = payload.as_struct_opt().ok_or(Error::Corrupt("stored sample values differ"))?;
    let mut columns = Vec::new();
    for name in METADATA {
        columns.push((name.to_owned(), storage.column_by_name(name).ok_or(Error::Corrupt("stored sample metadata missing"))?.clone()));
    }
    let keys = payload.fields().iter().map(|field| field.name().clone()).collect::<Vec<_>>();
    columns.extend(keys.iter().zip(payload.columns()).map(|(key, column)| (format!("values.{key}"), column.clone())));
    adapt(&RecordBatch::try_from_iter(columns)?, &keys)
}

/// Shape Values for a Registered Layout: Fields Match by Name, Numbers Convert Exactly and Absent Optional Fields Are Null.
pub(crate) fn conform(array: &ArrayRef, target: &DataType) -> Result<ArrayRef> {
    if array.data_type() == target {
        return Ok(array.clone());
    }
    let refused = || Error::Data("publish sample values matching the stream's declared row");
    Ok(match target {
        DataType::Struct(fields) => {
            let source = array.as_struct_opt().ok_or_else(refused)?;
            let columns = fields
                .iter()
                .map(|field| match source.column_by_name(field.name()) {
                    Some(column) => conform(column, field.data_type()),
                    None if field.is_nullable() => Ok(new_null_array(field.data_type(), source.len())),
                    None => Err(refused()),
                })
                .collect::<Result<Vec<_>>>()?;
            if fields.is_empty() {
                Arc::new(StructArray::new_empty_fields(source.len(), source.nulls().cloned()))
            } else {
                Arc::new(StructArray::try_new(fields.clone(), columns, source.nulls().cloned())?)
            }
        }
        DataType::List(item) => {
            let source = array.as_list_opt::<i32>().ok_or_else(refused)?;
            let values = conform(source.values(), item.data_type())?;
            Arc::new(ListArray::try_new(item.clone(), source.offsets().clone(), values, source.nulls().cloned())?)
        }
        DataType::Int32 => Arc::new(signed(array)?.try_unary::<_, Int32Type, _>(|value| i32::try_from(value).map_err(|_| overflow()))?),
        DataType::Int64 => Arc::new(signed(array)?),
        DataType::UInt32 => Arc::new(unsigned(array)?.try_unary::<_, UInt32Type, _>(|value| u32::try_from(value).map_err(|_| overflow()))?),
        DataType::UInt64 => Arc::new(unsigned(array)?),
        DataType::Float32 => Arc::new(float(array)?.unary::<_, Float32Type>(|value| value as f32)),
        DataType::Float64 => Arc::new(float(array)?),
        _ => return Err(refused()),
    })
}

/* === Private Functions === */

/// Widen Every Number to Its 64-Bit Kind, the Layout Every Sample Reader Expects.
fn widen(array: &ArrayRef) -> Result<ArrayRef> {
    Ok(match array.data_type() {
        DataType::Struct(fields) => {
            let source = array.as_struct();
            if fields.is_empty() {
                return Ok(Arc::new(StructArray::new_empty_fields(source.len(), source.nulls().cloned())));
            }
            let columns = source.columns().iter().map(widen).collect::<Result<Vec<_>>>()?;
            let fields = fields.iter().zip(&columns).map(|(field, column)| plain(field, column.data_type().clone())).collect::<Fields>();
            Arc::new(StructArray::try_new(fields, columns, source.nulls().cloned())?)
        }
        DataType::List(item) => {
            let source = array.as_list::<i32>();
            let values = widen(source.values())?;
            Arc::new(ListArray::try_new(
                plain(item, values.data_type().clone()),
                source.offsets().clone(),
                values,
                source.nulls().cloned(),
            )?)
        }
        DataType::Int32 => Arc::new(signed(array)?),
        DataType::UInt32 => Arc::new(unsigned(array)?),
        DataType::Float32 => Arc::new(float(array)?),
        _ => array.clone(),
    })
}

fn plain(field: &FieldRef, kind: DataType) -> FieldRef {
    Arc::new(Field::new(field.name(), kind, field.is_nullable()))
}

fn signed(array: &ArrayRef) -> Result<arrow_array::Int64Array> {
    if let Some(values) = array.as_primitive_opt::<Int64Type>() {
        return Ok(values.clone());
    }
    if let Some(values) = array.as_primitive_opt::<Int32Type>() {
        return Ok(values.unary(i64::from));
    }
    if let Some(values) = array.as_primitive_opt::<UInt32Type>() {
        return Ok(values.unary(i64::from));
    }
    if let Some(values) = array.as_primitive_opt::<UInt64Type>() {
        return Ok(values.try_unary(|value| i64::try_from(value).map_err(|_| overflow()))?);
    }
    Err(Error::Data("publish integer values for integer stream fields"))
}

fn unsigned(array: &ArrayRef) -> Result<arrow_array::UInt64Array> {
    if let Some(values) = array.as_primitive_opt::<UInt64Type>() {
        return Ok(values.clone());
    }
    if let Some(values) = array.as_primitive_opt::<UInt32Type>() {
        return Ok(values.unary(u64::from));
    }
    if let Some(values) = array.as_primitive_opt::<Int64Type>() {
        return Ok(values.try_unary(|value| u64::try_from(value).map_err(|_| overflow()))?);
    }
    if let Some(values) = array.as_primitive_opt::<Int32Type>() {
        return Ok(values.try_unary(|value| u64::try_from(value).map_err(|_| overflow()))?);
    }
    Err(Error::Data("publish integer values for integer stream fields"))
}

fn float(array: &ArrayRef) -> Result<arrow_array::Float64Array> {
    if let Some(values) = array.as_primitive_opt::<Float64Type>() {
        return Ok(values.clone());
    }
    if let Some(values) = array.as_primitive_opt::<Float32Type>() {
        return Ok(values.unary(f64::from));
    }
    Err(Error::Data("publish floating point values for floating point stream fields"))
}

fn overflow() -> arrow_schema::ArrowError {
    arrow_schema::ArrowError::ComputeError("sample value outside its declared integer range".into())
}

/* === Tests === */
