/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Count the Instructions of Product Protocol Encoding and Decoding

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::hint::black_box;

// Third Party Imports
use gungraun::{library_benchmark, library_benchmark_group, main};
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

/// One Product Response Shaped Like a Live Page Read.
enum Fixture {
    Records(Box<RecordsListResponse>),
    Samples(SamplesListResponse),
    Plot(PlotFrame),
    Report(Box<ReportsGetResponse>),
}

/* === Traits === */

/* === Implementations === */

impl Fixture {
    fn encode(&self) -> Vec<u8> {
        match self {
            Self::Records(message) => message.encode_to_vec(),
            Self::Samples(message) => message.encode_to_vec(),
            Self::Plot(message) => message.encode_to_vec(),
            Self::Report(message) => message.encode_to_vec(),
        }
    }

    /// Decode Bytes Into a Message of This Fixture's Type.
    fn decode(&self, bytes: &[u8]) -> Self {
        let decoded = match self {
            Self::Records(_) => RecordsListResponse::decode(bytes).map(|message| Self::Records(Box::new(message))),
            Self::Samples(_) => SamplesListResponse::decode(bytes).map(Self::Samples),
            Self::Plot(_) => PlotFrame::decode(bytes).map(Self::Plot),
            Self::Report(_) => ReportsGetResponse::decode(bytes).map(|message| Self::Report(Box::new(message))),
        };
        decoded.expect("Decode the Encoded Protocol Fixture")
    }
}

/* === Public Functions === */

/* === Private Functions === */

#[library_benchmark]
#[bench::records_128(records())]
#[bench::rows_1024(samples())]
#[bench::series_4_points_1024(plot())]
#[bench::report(report())]
fn encode(fixture: Fixture) -> Vec<u8> {
    black_box(black_box(&fixture).encode())
}

#[library_benchmark]
#[bench::records_128(encoded(records()))]
#[bench::rows_1024(encoded(samples()))]
#[bench::series_4_points_1024(encoded(plot()))]
#[bench::report(encoded(report()))]
fn decode((fixture, bytes): (Fixture, Vec<u8>)) -> Fixture {
    black_box(fixture.decode(black_box(&bytes)))
}

library_benchmark_group!(name = protocol, benchmarks = [encode, decode]);

main!(library_benchmark_groups = protocol);

fn encoded(fixture: Fixture) -> (Fixture, Vec<u8>) {
    let bytes = fixture.encode();
    (fixture, bytes)
}

fn timestamp() -> Timestamp {
    Timestamp { seconds: 1_700_000_000, nanos: 0 }
}

fn scope() -> EvidenceScope {
    EvidenceScope {
        execution_id: Some("00000000-0000-7000-8000-000000000001".into()),
        ..Default::default()
    }
}

fn records() -> Fixture {
    Fixture::Records(Box::new(RecordsListResponse {
        records: (0..128)
            .map(|index| CapturedRecord {
                record_id: format!("00000000-0000-7000-8000-{index:012x}"),
                record_type: "thermal.cycle.door".into(),
                sequence: index,
                schema_version: 1,
                timestamp: Some(timestamp()),
                received_at: Some(timestamp()),
                scope: Some(scope()),
                payload: vec![8, 1],
                ..Default::default()
            })
            .collect(),
        count: 128,
        ..Default::default()
    }))
}

fn samples() -> Fixture {
    Fixture::Samples(SamplesListResponse {
        samples: (0..1024)
            .map(|index| SampleRow {
                kind: Some(Kind::Raw(TelemetrySample {
                    sample_id: format!("00000000-0000-7000-8000-{index:012x}"),
                    stream: "thermal.cycle.counter".into(),
                    schema_version: 1,
                    sequence: index,
                    timestamp: Some(timestamp()),
                    received_at: Some(timestamp()),
                    scope: Some(scope()),
                    payload: vec![8, 1],
                    ..Default::default()
                })),
            })
            .collect(),
        ..Default::default()
    })
}

fn plot() -> Fixture {
    Fixture::Plot(PlotFrame {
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
    })
}

fn report() -> Fixture {
    Fixture::Report(Box::new(ReportsGetResponse {
        report: Some(ReportMetadata {
            test_cycle_id: "00000000-0000-7000-8000-000000000002".into(),
            test_execution_id: Some("00000000-0000-7000-8000-000000000001".into()),
            identifier: "thermal.report".into(),
            metadata: Some(Metadata {
                identifier: "thermal.report".into(),
                label: "Thermal Report".into(),
                ..Default::default()
            }),
            generated_at: Some(timestamp()),
            origin: ReportOrigin::Sealed as i32,
            ..Default::default()
        }),
        ..Default::default()
    }))
}

/* === Tests === */
