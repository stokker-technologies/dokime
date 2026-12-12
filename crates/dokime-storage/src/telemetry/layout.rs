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
use arrow_array::{Array, ArrayRef, ListArray, StructArray, new_null_array};
use arrow_schema::{DataType, TimeUnit};
use harmos_query::columnar::{ColumnKind, ColumnSource};
use harmos_storage::{Identifier, PayloadEncoding, SchemaKey};

// Local Imports
use super::codec::Codec;
use crate::{Error, Result};

/* === Constants === */

/// Every Execution Stream's Schema Identifier Starts Here, So the Backend Knows Which Chunks Hold Samples.
pub(crate) const PREFIX: &str = "dokime.stream/";

/// The Time Zone of Storage's Source Times.
pub(crate) const ZONE: &str = "UTC";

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

/// The Type of Storage's Source Times.
pub(crate) fn time() -> DataType {
    DataType::Timestamp(TimeUnit::Nanosecond, Some(ZONE.into()))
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
