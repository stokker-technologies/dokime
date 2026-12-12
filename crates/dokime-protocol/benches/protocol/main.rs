/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Measure Product Protocol Encoding and Decoding

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{env, error::Error, fs::OpenOptions, hint::black_box, io::Write};

// Third Party Imports
use criterion::Criterion;
use prost::Message;
use prost_types::Timestamp;

// Local Imports
use dokime_protocol::{
    host::{
        ReportMetadata, ReportOrigin, ReportsGetResponse,
        evidence::{CapturedRecord, RecordsListResponse, SampleRow, SamplesListResponse, TelemetrySample, sample_row::Kind},
        plots::{NullableNumber, PlotColumn, PlotFrame},
    },
    model::{EvidenceScope, Metadata},
};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

fn main() -> Result<(), Box<dyn Error>> {
    let mut criterion = Criterion::default().configure_from_args();
    let timestamp = Timestamp { seconds: 1_700_000_000, nanos: 0 };
    let scope = EvidenceScope {
        execution_id: Some("00000000-0000-7000-8000-000000000001".into()),
        ..Default::default()
    };
    let records = RecordsListResponse {
        records: (0..128)
            .map(|index| CapturedRecord {
                record_id: format!("00000000-0000-7000-8000-{index:012x}"),
                record_type: "thermal.cycle.door".into(),
                sequence: index,
                schema_version: 1,
                timestamp: Some(timestamp),
                received_at: Some(timestamp),
                scope: Some(scope.clone()),
                payload: vec![8, 1],
                ..Default::default()
            })
            .collect(),
        count: 128,
        ..Default::default()
    };
    let samples = SamplesListResponse {
        samples: (0..1024)
            .map(|index| SampleRow {
                kind: Some(Kind::Raw(TelemetrySample {
                    sample_id: format!("00000000-0000-7000-8000-{index:012x}"),
                    stream: "thermal.cycle.counter".into(),
                    schema_version: 1,
                    sequence: index,
                    timestamp: Some(timestamp),
                    received_at: Some(timestamp),
                    scope: Some(scope.clone()),
                    payload: vec![8, 1],
                    ..Default::default()
                })),
            })
            .collect(),
        ..Default::default()
    };
    let frame = PlotFrame {
        time: (0..1024).map(|index| index as f64 / 1000.0).collect(),
        series: (0..4)
            .map(|_| PlotColumn {
                y: (0..1024).map(|index| NullableNumber { value: Some(index as f64) }).collect(),
                ..Default::default()
            })
            .collect(),
        point_count: 1024,
        signature: "thermal.cycle.counter".into(),
        ..Default::default()
    };
    let report = ReportsGetResponse {
        report: Some(ReportMetadata {
            test_cycle_id: "00000000-0000-7000-8000-000000000002".into(),
            test_execution_id: Some("00000000-0000-7000-8000-000000000001".into()),
            identifier: "thermal.report".into(),
            metadata: Some(Metadata {
                identifier: "thermal.report".into(),
                label: "Thermal Report".into(),
                ..Default::default()
            }),
            generated_at: Some(timestamp),
            origin: ReportOrigin::Sealed as i32,
            ..Default::default()
        }),
        ..Default::default()
    };
    let sizes = [
        measure(&mut criterion, "evidence/records_128", records),
        measure(&mut criterion, "samples/rows_1024", samples),
        measure(&mut criterion, "plots/series_4_points_1024", frame),
        measure(&mut criterion, "reports/response", report),
    ];
    // Encoded Sizes Are Exact, So They Join The Criterion Timings As Shared Benchmark Rows.
    let mut output = env::var_os("BENCH_OUTPUT").map(|path| OpenOptions::new().create(true).append(true).open(path)).transpose()?;
    for (case, size) in sizes {
        let row = format!(r#"{{"case":"{case}","metric":"encoded_size","unit":"bytes","value":{size}}}"#);
        println!("BENCH {row}");
        if let Some(output) = output.as_mut() {
            writeln!(output, "{row}")?;
        }
    }
    criterion.final_summary();
    Ok(())
}

fn measure<T: Message + Default>(criterion: &mut Criterion, name: &'static str, message: T) -> (&'static str, usize) {
    let encoded = message.encode_to_vec();
    criterion.bench_function(&format!("{name}/encode"), |bench| bench.iter(|| black_box(&message).encode_to_vec()));
    criterion.bench_function(&format!("{name}/decode"), |bench| {
        bench.iter(|| T::decode(black_box(encoded.as_slice())).expect("Decode the Encoded Protocol Fixture"))
    });
    (name, encoded.len())
}

/* === Tests === */
