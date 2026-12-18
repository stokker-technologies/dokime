/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Durable Arrow IPC Blocks and Metadata-Only Finalization

/* === Modules === */

mod projection;

/* === Re-Exports === */

pub(crate) use projection::Projection;

/* === Imports === */

// Standard Library Imports
use std::{
    fs::{File, OpenOptions},
    io::{self, BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
};

#[cfg(test)]
use std::mem;

// Third Party Imports
use arrow_array::RecordBatch;
use arrow_buffer::Buffer;
use arrow_ipc::{
    Block, MetadataVersion,
    convert::IpcSchemaEncoder,
    writer::{DictionaryTracker, IpcDataGenerator, IpcWriteContext, IpcWriteOptions, write_message},
};
use arrow_schema::Schema;
use arrow_schema::SchemaRef;
use sha2::{
    Digest, Sha256,
    digest::common::hazmat::{SerializableState, SerializedState},
};

#[cfg(test)]
use arrow_ipc::reader::FileDecoder;

// Local Imports
use super::{Error, Result};

/* === Constants === */

/// ZSTD Level for Stream Batches.
const ZSTD_LEVEL: i32 = 1;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// A Durable, Footer-Less Arrow File That Grows by Synced Batches and Rolls Back to Its Last Committed Prefix.
pub(crate) struct Writer {
    file: HashedFile,

    #[cfg(test)]
    fail_sync: bool,
}

/// A Write That Counts and Hashes Every Byte Written Through It.
struct Hashed<W> {
    file: W,
    hash: Sha256,
    length: u64,
}

type HashedFile = Hashed<File>;

/// An Arrow File Written Once, in Order, to Any Output, Such as an Archive Member.
pub(crate) struct Export<W: Write> {
    output: Hashed<W>,
    schema: SchemaRef,
    blocks: Vec<Block>,
}

/// One Record Batch Message, Encoded and Hashed Apart From Any File So It Can Be Built in Parallel.
///
/// Message bytes do not depend on where they land: the IPC prefix and padding are relative to the
/// message itself, so writing them at any offset yields the bytes a direct append would.
pub(crate) struct Encoded {
    bytes: Vec<u8>,
    metadata_bytes: u32,
    body_bytes: u64,
    rows: u64,
    sha256: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct BatchIndex {
    pub offset: u64,
    pub metadata_bytes: u32,
    pub body_bytes: u64,
    pub rows: u64,
    pub sha256: [u8; 32],
}

#[derive(Clone)]
pub(crate) struct Checkpoint {
    pub end: u64,
    pub hash: Vec<u8>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Writer {
    pub(crate) fn resume(path: &Path, checkpoint: &Checkpoint) -> Result<Self> {
        let file = OpenOptions::new().write(true).open(path)?;
        if file.metadata()?.len() < checkpoint.end {
            return Err(Error::Corrupt("IPC committed prefix is missing"));
        }
        let mut writer = Self {
            file: HashedFile {
                file,
                hash: hash_state(&checkpoint.hash)?,
                length: checkpoint.end,
            },
            #[cfg(test)]
            fail_sync: false,
        };
        writer.rollback(checkpoint)?;
        Ok(writer)
    }

    pub fn create(path: &Path, schema: SchemaRef) -> Result<Self> {
        let file = OpenOptions::new().create_new(true).write(true).open(path)?;
        let mut file = HashedFile { file, hash: Sha256::new(), length: 0 };
        header(&mut file, &schema)?;
        {
            let _span = tracing::debug_span!("ingest.ipc.sync").entered();
            file.file.sync_all()?;
        }
        sync_parent(path)?;
        Ok(Self {
            file,
            #[cfg(test)]
            fail_sync: false,
        })
    }

    #[cfg(test)]
    pub(crate) fn fail_next_sync(&mut self) {
        self.fail_sync = true;
    }

    pub fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            end: self.file.length,
            hash: self.file.hash.serialize().to_vec(),
        }
    }

    /// Encode, Write and Sync One Batch.
    #[cfg(test)]
    pub fn append(&mut self, batch: &RecordBatch) -> Result<BatchIndex> {
        let encoded = encode(&batch.schema(), batch)?;
        let index = self.write(&encoded)?;
        self.sync()?;
        Ok(index)
    }

    /// Write One Encoded Batch After the Current End; It Is Durable Only After [`Writer::sync`].
    pub(crate) fn write(&mut self, encoded: &Encoded) -> Result<BatchIndex> {
        let index = BatchIndex {
            offset: self.file.length,
            metadata_bytes: encoded.metadata_bytes,
            body_bytes: encoded.body_bytes,
            rows: encoded.rows,
            sha256: encoded.sha256,
        };
        self.file.write_all(&encoded.bytes)?;
        Ok(index)
    }

    /// Make Every Written Batch Durable.
    pub(crate) fn sync(&mut self) -> Result<()> {
        #[cfg(test)]
        if mem::take(&mut self.fail_sync) {
            return Err(Error::Io(io::Error::other("injected batch sync failure")));
        }
        let _span = tracing::debug_span!("ingest.ipc.sync").entered();
        self.file.file.sync_all()?;
        Ok(())
    }

    // Restore The Last Committed Prefix After A Failed Append Or Catalog Commit.
    pub fn rollback(&mut self, checkpoint: &Checkpoint) -> Result<()> {
        self.file.file.set_len(checkpoint.end)?;
        self.file.file.seek(SeekFrom::Start(checkpoint.end))?;
        self.file.hash = hash_state(&checkpoint.hash)?;
        self.file.length = checkpoint.end;
        Ok(())
    }
}

impl BatchIndex {
    fn block(&self) -> Result<Block> {
        let offset = i64::try_from(self.offset).map_err(|_| Error::Corrupt("IPC offset exceeds range"))?;
        let metadata = i32::try_from(self.metadata_bytes).map_err(|_| Error::Corrupt("IPC metadata exceeds range"))?;
        let body = i64::try_from(self.body_bytes).map_err(|_| Error::Corrupt("IPC body exceeds range"))?;
        Ok(Block::new(offset, metadata, body))
    }

    pub fn end(&self) -> Result<u64> {
        self.offset
            .checked_add(u64::from(self.metadata_bytes))
            .and_then(|end| end.checked_add(self.body_bytes))
            .ok_or(Error::Corrupt("IPC block end overflows"))
    }
}

impl<W: Write> Export<W> {
    pub(crate) fn new(output: W, schema: SchemaRef) -> Result<Self> {
        let mut output = Hashed {
            file: output,
            hash: Sha256::new(),
            length: 0,
        };
        header(&mut output, &schema)?;
        Ok(Self { output, schema, blocks: Vec::new() })
    }

    pub(crate) fn write(&mut self, batch: &RecordBatch) -> Result<()> {
        let encoded = encode(&self.schema, batch)?;
        let index = BatchIndex {
            offset: self.output.length,
            metadata_bytes: encoded.metadata_bytes,
            body_bytes: encoded.body_bytes,
            rows: encoded.rows,
            sha256: encoded.sha256,
        };
        self.blocks.push(index.block()?);
        self.output.write_all(&encoded.bytes)?;
        Ok(())
    }

    /// Write the Footer, Returning the File's Length and SHA-256.
    pub(crate) fn finish(mut self) -> Result<(u64, [u8; 32])> {
        write_footer(&mut self.output, &self.schema, &self.blocks)?;
        Ok((self.output.length, self.output.hash.finalize().into()))
    }
}

impl<W: Write> Write for Hashed<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let write_span = tracing::debug_span!("ingest.ipc.write").entered();
        let written = self.file.write(bytes)?;
        drop(write_span);
        let _hash = tracing::debug_span!("ingest.ipc.hash").entered();
        self.hash.update(&bytes[..written]);
        self.length += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Encoded {
    /// A Chunk's Running SHA-256 State Extended by This Message's Bytes; a Chunk Starts From None.
    pub(crate) fn extend_hash(&self, state: Option<&[u8]>) -> Result<Vec<u8>> {
        let mut hash = state.map(hash_state).transpose()?.unwrap_or_default();
        hash.update(&self.bytes);
        Ok(hash.serialize().to_vec())
    }
}

/* === Public Functions === */

/// Encode One Batch of the Given Schema as a Compressed Record Batch Message.
pub(crate) fn encode(schema: &SchemaRef, batch: &RecordBatch) -> Result<Encoded> {
    if batch.schema() != *schema {
        return Err(Error::Data("encode batches with the Arrow writer's schema"));
    }
    let options = options()?;
    let (dictionaries, message) =
        IpcDataGenerator::default().encode(batch, &mut DictionaryTracker::new(true), &options, &mut IpcWriteContext::default())?;
    if !dictionaries.is_empty() {
        return Err(Error::Data("telemetry IPC does not use dictionary encoding"));
    }
    let mut bytes = Vec::new();
    let (metadata, body) = write_message(&mut bytes, message, &options)?;
    Ok(Encoded {
        metadata_bytes: u32::try_from(metadata).map_err(|_| Error::Data("IPC metadata length overflows"))?,
        body_bytes: body as u64,
        rows: batch.num_rows() as u64,
        sha256: Sha256::digest(&bytes).into(),
        bytes,
    })
}

#[cfg(test)]
pub(crate) fn read_batch(path: &Path, schema: SchemaRef, index: &BatchIndex) -> Result<RecordBatch> {
    let buffer = read_buffer(&mut BufReader::new(File::open(path)?), index)?;
    let decoder = FileDecoder::new(schema, MetadataVersion::V5);
    let batch = decoder.read_record_batch(&index.block()?, &buffer)?.ok_or(Error::Corrupt("IPC block is not a record batch"))?;
    if batch.num_rows() as u64 != index.rows {
        return Err(Error::Corrupt("IPC batch row count differs"));
    }
    Ok(batch)
}

pub(crate) fn decode_query_buffer(buffer: &Buffer, index: &BatchIndex, projection: &Projection, maximum: usize) -> Result<RecordBatch> {
    projection.check_budget(buffer, index, maximum)?;
    projection.decode(buffer, index)
}

/// Read a Chunk's Consecutive Messages Between `offset` and `end`, Verified Against Its Running SHA-256 State, and Index
/// Each Message Within Its Own Buffer.
pub(crate) fn read_span(
    file: &mut BufReader<File>, offset: u64, end: u64, hash: &[u8], maximum: usize,
) -> Result<Vec<(Buffer, BatchIndex)>> {
    let length = end.checked_sub(offset).ok_or(Error::Corrupt("IPC chunk span is reversed"))?;
    if length > maximum as u64 {
        return Err(Error::Data("query batch exceeds working budget"));
    }
    let length = usize::try_from(length).map_err(|_| Error::Corrupt("IPC chunk exceeds address space"))?;
    let position = file.stream_position()?;
    file.seek_relative(offset as i64 - position as i64)?;
    let mut bytes = vec![0; length];
    file.read_exact(&mut bytes)?;
    if Sha256::digest(&bytes).as_slice() != hash_state(hash)?.finalize().as_slice() {
        return Err(Error::Corrupt("IPC chunk digest differs from catalog"));
    }
    let buffer = Buffer::from_vec(bytes);
    let mut messages = Vec::new();
    let mut start = 0;
    while start < buffer.len() {
        let corrupt = || Error::Corrupt("IPC chunk message framing is invalid");
        let prefix = buffer.get(start..start + 8).ok_or_else(corrupt)?;
        if prefix[..4] != [255; 4] {
            return Err(corrupt());
        }
        let metadata = 8 + u32::from_le_bytes(prefix[4..8].try_into().unwrap()) as usize;
        let header = buffer.get(start + 8..start + metadata).ok_or_else(corrupt)?;
        let message = arrow_ipc::root_as_message(header).map_err(|_| corrupt())?;
        let rows = message.header_as_record_batch().ok_or_else(corrupt)?.length();
        let body = usize::try_from(message.bodyLength()).map_err(|_| corrupt())?;
        let next =
            start.checked_add(metadata).and_then(|end| end.checked_add(body)).filter(|end| *end <= buffer.len()).ok_or_else(corrupt)?;
        let index = BatchIndex {
            offset: offset + start as u64,
            metadata_bytes: metadata as u32,
            body_bytes: body as u64,
            rows: u64::try_from(rows).map_err(|_| corrupt())?,
            sha256: [0; 32],
        };
        messages.push((buffer.slice_with_length(start, next - start), index));
        start = next;
    }
    Ok(messages)
}

/* === Private Functions === */

/// Read One Batch; Adjacent Batches Share the Reader's Buffered Reads.
#[cfg(test)]
fn read_buffer(file: &mut BufReader<File>, index: &BatchIndex) -> Result<Buffer> {
    let position = file.stream_position()?;
    file.seek_relative(index.offset as i64 - position as i64)?;
    let length = usize::try_from(index.end()? - index.offset).map_err(|_| Error::Corrupt("IPC block exceeds address space"))?;
    let mut bytes = vec![0; length];
    file.read_exact(&mut bytes)?;
    if Sha256::digest(&bytes).as_slice() != index.sha256 {
        return Err(Error::Corrupt("IPC batch digest differs from catalog"));
    }
    Ok(Buffer::from_vec(bytes))
}

fn options() -> Result<IpcWriteOptions> {
    Ok(IpcWriteOptions::try_new(8, false, MetadataVersion::V5)?
        .try_with_compression(Some(arrow_ipc::CompressionType::ZSTD))?
        .try_with_compression_level(Some(ZSTD_LEVEL))?)
}

fn hash_state(bytes: &[u8]) -> Result<Sha256> {
    let state = SerializedState::<Sha256>::try_from(bytes).map_err(|_| Error::Corrupt("IPC hash checkpoint length differs"))?;
    Sha256::deserialize(&state).map_err(|_| Error::Corrupt("IPC hash checkpoint is invalid"))
}

/// The Arrow File Prefix and Schema Message; IPC V5 Uses Eight-Byte Alignment and a Continuation Prefix.
fn header<W: Write>(file: &mut Hashed<W>, schema: &SchemaRef) -> Result<()> {
    let options = options()?;
    file.write_all(b"ARROW1\0\0")?;
    let message = IpcDataGenerator::default().schema_to_bytes_with_dictionary_tracker(schema, &mut DictionaryTracker::new(true), &options);
    write_message(file, message, &options)?;
    Ok(())
}

fn write_footer<W: Write>(file: &mut Hashed<W>, schema: &Schema, blocks: &[Block]) -> Result<()> {
    file.write_all(&[255, 255, 255, 255, 0, 0, 0, 0])?;
    let mut builder = flatbuffers::FlatBufferBuilder::new();
    let batches = builder.create_vector(blocks);
    let dictionaries = builder.create_vector::<Block>(&[]);
    let schema = IpcSchemaEncoder::new().schema_to_fb_offset(&mut builder, schema);
    let root = arrow_ipc::Footer::create(
        &mut builder,
        &arrow_ipc::FooterArgs {
            version: MetadataVersion::V5,
            schema: Some(schema),
            dictionaries: Some(dictionaries),
            recordBatches: Some(batches),
            custom_metadata: None,
        },
    );
    builder.finish(root, None);
    let bytes = builder.finished_data();
    let length = i32::try_from(bytes.len()).map_err(|_| Error::Data("IPC footer exceeds format range"))?;
    file.write_all(bytes)?;
    file.write_all(&length.to_le_bytes())?;
    file.write_all(b"ARROW1")?;
    Ok(())
}

pub(crate) fn sync_parent(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let parent = File::open(path.parent().ok_or(Error::Data("IPC file has no parent"))?)?;
        let _span = tracing::debug_span!("ingest.ipc.sync").entered();
        parent.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;
    use arrow_array::{Int64Array, StringArray};
    use arrow_ipc::{reader::FileReader, writer::FileWriter};
    use arrow_schema::{DataType, Field, Schema};
    use std::{fs, result, sync::Arc};
    fn batch() -> RecordBatch {
        RecordBatch::try_new(
            Arc::new(Schema::new(vec![Field::new("integer", DataType::Int64, true), Field::new("text", DataType::Utf8, true)])),
            vec![
                Arc::new(Int64Array::from(vec![Some(-5), None, Some(i64::MAX)])),
                Arc::new(StringArray::from(vec![Some("hi"), Some("世界"), None])),
            ],
        )
        .unwrap()
    }
    #[test]
    fn separately_encoded_batches_match_the_arrow_file_writer_bytes() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("samples.arrow");
        let batch = batch();
        let mut writer = Writer::create(&path, batch.schema()).unwrap();
        writer.append(&batch).unwrap();
        let encoded = encode(&batch.schema(), &batch).unwrap();
        writer.write(&encoded).unwrap();
        writer.sync().unwrap();
        let ours = fs::read(&path).unwrap();
        let mut reference = Vec::new();
        let mut file = FileWriter::try_new_with_options(&mut reference, &batch.schema(), options().unwrap()).unwrap();
        file.write(&batch).unwrap();
        file.write(&batch).unwrap();
        file.finish().unwrap();
        drop(file);
        assert_eq!(ours, reference[..ours.len()]);
    }
    #[test]
    fn export_writes_a_readable_arrow_file_with_its_length_and_digest() {
        let batch = batch();
        let mut ours = Vec::new();
        let mut export = Export::new(&mut ours, batch.schema()).unwrap();
        export.write(&batch).unwrap();
        export.write(&batch).unwrap();
        let (length, digest) = export.finish().unwrap();
        assert_eq!((length, digest), (ours.len() as u64, <[u8; 32]>::from(Sha256::digest(&ours))));
        let read = FileReader::try_new(std::io::Cursor::new(ours), None).unwrap().collect::<result::Result<Vec<_>, _>>().unwrap();
        assert_eq!(read, vec![batch.clone(), batch]);
    }
    #[test]
    fn rollback_restores_hash_and_length() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("samples.arrow");
        let batch = batch();
        let mut writer = Writer::create(&path, batch.schema()).unwrap();
        let checkpoint = writer.checkpoint();
        writer.fail_next_sync();
        assert!(writer.append(&batch).is_err());
        writer.rollback(&checkpoint).unwrap();
        let index = writer.append(&batch).unwrap();
        let bytes = fs::read(&path).unwrap();
        let committed = writer.checkpoint();
        assert_eq!(committed.end, bytes.len() as u64);
        assert_eq!(<[u8; 32]>::from(hash_state(&committed.hash).unwrap().finalize()), <[u8; 32]>::from(Sha256::digest(&bytes)));
        assert_eq!(read_batch(&path, batch.schema(), &index).unwrap(), batch);
    }
    #[test]
    fn zstd_batches_round_trip_and_resume_drops_uncommitted_bytes() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("samples.arrow");
        let batch = batch();
        let mut writer = Writer::create(&path, batch.schema()).unwrap();
        let first = writer.append(&batch).unwrap();
        let second = writer.append(&batch).unwrap();
        let checkpoint = writer.checkpoint();
        let mut corrupt = second.clone();
        corrupt.sha256[0] ^= 1;
        assert!(read_batch(&path, batch.schema(), &corrupt).is_err());
        assert_eq!(read_batch(&path, batch.schema(), &second).unwrap(), batch);
        // Simulate A Crash During The Next Write.
        drop(writer);
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(b"uncommitted partial batch").unwrap();
        drop(file);
        let before = fs::read(&path).unwrap()[..checkpoint.end as usize].to_vec();
        let mut writer = Writer::resume(&path, &checkpoint).unwrap();
        assert_eq!(fs::read(&path).unwrap(), before);
        let third = writer.append(&batch).unwrap();
        for index in [first, second, third] {
            assert_eq!(read_batch(&path, batch.schema(), &index).unwrap(), batch);
        }
    }
}
