/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Reporting Tables: Rows the Host Publishes, Landed as Parquet in a Mirrored Database for Power BI

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::sync::Arc;

// Third Party Imports
use arrow_array::{ArrayRef, Int32Array, RecordBatch};
use arrow_ipc::reader::StreamReader;
use arrow_schema::{DataType, Field, Schema};
use parquet::arrow::ArrowWriter;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::WriterProperties;

// Local Imports
use dokime::{Error, Result};

/* === Constants === */

/// The Column Open Mirroring Reads Each Row's Change From; It Must Come Last.
pub const ROW_MARKER: &str = "__rowMarker__";
/// Insert the Row, or Replace the Row Holding the Same Keys.
const UPSERT: i32 = 4;

/* === Public Functions === */

/// The Rows of One Arrow IPC Stream as One Parquet File, Each Row Marked as an Upsert.
pub fn parquet(stream: &[u8]) -> Result<Vec<u8>> {
    let invalid = |source: &dyn std::fmt::Display| Error::Invalid(format!("Publish a Reporting Table: {source}"));
    let reader = StreamReader::try_new(stream, None).map_err(|source| invalid(&source))?;
    let source = reader.schema();
    let mut fields = source.fields().iter().cloned().collect::<Vec<_>>();
    fields.push(Arc::new(Field::new(ROW_MARKER, DataType::Int32, false)));
    let schema = Arc::new(Schema::new(fields));
    let properties = WriterProperties::builder().set_compression(Compression::ZSTD(ZstdLevel::default())).build();
    let mut file = Vec::new();
    let mut writer = ArrowWriter::try_new(&mut file, schema.clone(), Some(properties)).map_err(|source| invalid(&source))?;
    for batch in reader {
        let batch = batch.map_err(|source| invalid(&source))?;
        let mut columns = batch.columns().to_vec();
        columns.push(Arc::new(Int32Array::from(vec![UPSERT; batch.num_rows()])) as ArrayRef);
        writer
            .write(&RecordBatch::try_new(schema.clone(), columns).map_err(|source| invalid(&source))?)
            .map_err(|source| invalid(&source))?;
    }
    writer.close().map_err(|source| invalid(&source))?;
    Ok(file)
}

/// A Table Folder's `_metadata.json`: the Key Columns, Files Read by Their Time, Rows Upserted by Default.
pub fn metadata(keys: &[String]) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "keyColumns": keys,
        "fileDetectionStrategy": "LastUpdateTimeFileDetection",
        "isUpsertDefaultRowMarker": true,
    }))
    .expect("plain JSON serializes")
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{ROW_MARKER, metadata, parquet};
    use arrow_array::{Int32Array, RecordBatch, StringArray};
    use arrow_ipc::writer::StreamWriter;
    use arrow_schema::{DataType, Field, Schema};
    use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
    use std::sync::Arc;

    #[test]
    fn rows_land_with_the_upsert_marker_last() {
        let schema = Arc::new(Schema::new(vec![Field::new("execution_id", DataType::Utf8, false)]));
        let batch = RecordBatch::try_new(schema.clone(), vec![Arc::new(StringArray::from(vec!["a", "b"]))]).unwrap();
        let mut stream = Vec::new();
        let mut writer = StreamWriter::try_new(&mut stream, &schema).unwrap();
        writer.write(&batch).unwrap();
        writer.finish().unwrap();
        drop(writer);
        let path = std::env::temp_dir().join(format!("dokime-fabric-{}.parquet", std::process::id()));
        std::fs::write(&path, parquet(&stream).unwrap()).unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let read = ParquetRecordBatchReaderBuilder::try_new(file).unwrap().build().unwrap().next().unwrap().unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(read.schema().fields().last().unwrap().name(), ROW_MARKER);
        let marker = read.column(1).as_any().downcast_ref::<Int32Array>().unwrap();
        assert_eq!(marker.values().to_vec(), vec![4, 4]);
        let json: serde_json::Value = serde_json::from_slice(&metadata(&["execution_id".into()])).unwrap();
        assert_eq!(json["keyColumns"][0], "execution_id");
    }
}
