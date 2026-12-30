/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// A Window of Rows as Columns

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{marker::PhantomData, result};

// Third Party Imports
use ::harmos::sdk::encoding::{Buf, BufMut, DecodeContext, DecodeError, WireType, skip_field};
use prost_reflect::{DescriptorPool, MessageDescriptor};
use prost_types::FileDescriptorSet;

// Local Imports
use crate::{Error, Result, Stream};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The rows of one sampled window, already encoded in the columns message the library derives from their stream.
pub(crate) struct Columns<T> {
    encoded: Vec<u8>,
    marker: PhantomData<fn() -> T>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl<T: Stream> Columns<T> {
    /// Encode a window's rows, one for each of its samples.
    pub(crate) fn of(rows: &[T], count: u64) -> Result<Self> {
        if rows.len() as u64 != count {
            return Err(Error::Invalid(format!("Answer Sample Window: Return {count} Rows, One per Sample, Not {}", rows.len())));
        }
        let mut columns = Self::default();
        T::columns(rows, &mut columns.encoded);
        Ok(columns)
    }

    pub(crate) fn layout() -> result::Result<MessageDescriptor, String> {
        layout(T::types(), &T::name())
    }
}

impl<T> Default for Columns<T> {
    fn default() -> Self {
        Self { encoded: Vec::new(), marker: PhantomData }
    }
}

impl<T: Stream> prost::Message for Columns<T> {
    fn encode_raw(&self, buffer: &mut impl BufMut) {
        buffer.put_slice(&self.encoded);
    }
    // Written Only: the Host Decodes Columns by Their Descriptor.
    fn merge_field(&mut self, tag: u32, wire: WireType, buffer: &mut impl Buf, context: DecodeContext) -> result::Result<(), DecodeError> {
        skip_field(wire, tag, buffer, context)
    }
    fn encoded_len(&self) -> usize {
        self.encoded.len()
    }
    fn clear(&mut self) {
        self.encoded.clear();
    }
}

impl<T: Stream> ::harmos::sdk::Message for Columns<T> {
    // The Library Refuses a Row Without a Layout Before It Reads Either of These.
    fn name() -> String {
        Self::layout().map_or_else(|_| T::name(), |layout| layout.full_name().into())
    }
    fn types() -> FileDescriptorSet {
        Self::layout().map_or_else(
            |_| T::types(),
            |layout| FileDescriptorSet {
                file: layout.parent_pool().file_descriptor_protos().cloned().collect(),
            },
        )
    }
}

/* === Public Functions === */

/// The columns message of a row, refused for one that cannot be sampled in windows.
pub(crate) fn layout(types: FileDescriptorSet, row: &str) -> result::Result<MessageDescriptor, String> {
    let pool = DescriptorPool::from_file_descriptor_set(types).map_err(|error| error.to_string())?;
    let row = pool.get_message_by_name(row).ok_or_else(|| format!("Declare the Message {row}"))?;
    Ok(harmos_protocol::columns::derive(&row)?.columns)
}

/* === Private Functions === */

/* === Tests === */
