/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// The Soak's Pass or Fail: Lost Samples, Lost Log Bytes, Execution Failures, Reads That Slow With Run Age and a WAL That
// Stops Returning to Its Limit

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::Path;

// Third Party Imports
use prost::Message;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

// Local Imports
use super::load::{Observed, Recorder};
use super::{READ_TIMEOUT, Sample};
use dokime_protocol::model::{ArtifactMetadata, CaptureGap};
use dokime_storage::{Store, storage_defaults};

/* === Constants === */

/// How Much Slower a Read May Run in the Run's Last Quarter Than in Its First Before the Soak Fails.
const GROWTH: f64 = 3.0;
/// The Share of a Stream's Declared Rate Its Stored Samples Must Reach.
const RATE_FLOOR: f64 = 0.9;
/// Evidence That Names Lost Samples, Lost Capture Bytes or a Failed Execution.
const LOSS: [&str; 5] = ["streams:gap", "capture:gap", "execution:failure", "streams:failure", "cleanup:failure"];

/// How Many Times Its Limit the WAL May Reach Late in the Run: Drains Truncate It Within a Few Writer Turns, So Only a
/// WAL That Stopped Returning to Its Limit Grows Past This.
const WAL_SLACK: u64 = 4;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Fail on Stream and Capture Gaps and Failure Evidence, Read From the Closed Host's Root.
pub fn evidence(recorder: &Recorder, storage: &Path, execution: &str) -> Value {
    let read = Store::open(storage).and_then(|store| store.evidence_of_kinds(execution, &LOSS, i64::MAX as u64));
    let evidence = match read {
        Ok(evidence) => evidence,
        Err(error) => {
            recorder.fail("Loss Evidence Unreadable", error.to_string());
            return json!({ "error": error.to_string() });
        }
    };
    let mut missed = BTreeMap::<String, u64>::new();
    let gaps = evidence.iter().filter(|evidence| evidence.kind == "streams:gap").collect::<Vec<_>>();
    for gap in &gaps {
        let payload = serde_json::from_slice::<Value>(&gap.payload).unwrap_or_default();
        let stream = payload["stream"].as_str().unwrap_or("Unknown Stream").to_owned();
        *missed.entry(stream).or_default() += payload["missed"].as_u64().unwrap_or_default();
    }
    let summary = missed.iter().map(|(stream, missed)| format!("{stream} Missed {missed}")).collect::<Vec<_>>().join(", ");
    for _ in &gaps {
        recorder.fail("Stream Gaps", summary.clone());
    }
    let mut captures = 0;
    for evidence in &evidence {
        let text = String::from_utf8_lossy(&evidence.payload).into_owned();
        match evidence.kind.as_str() {
            "capture:gap" => {
                captures += 1;
                let gap = CaptureGap::decode(evidence.payload.as_slice()).map_or(text, |gap| format!("{gap:?}"));
                recorder.fail("Capture Gaps", gap);
            }
            "streams:gap" => {}
            kind => recorder.fail("Execution Failure", format!("{kind}: {text}")),
        }
    }
    json!({ "stream_gaps": gaps.len(), "missed": missed, "capture_gaps": captures })
}

/// Fail When a Stream Stored Fewer Samples per Second Than It Declares.
pub fn rate(recorder: &Recorder, stream: &str, rows: u64, seconds: f64, declared_hz: f64) -> Value {
    let stored_hz = rows as f64 / seconds;
    if stored_hz.is_nan() || stored_hz < declared_hz * RATE_FLOOR {
        recorder.fail(
            "Stored Rate Below Declared",
            format!("{stream}: {stored_hz:.1}/s Stored of {declared_hz}/s Declared Over {seconds:.0} s"),
        );
    }
    json!({ "stored_hz": stored_hz, "declared_hz": declared_hz })
}

/// Fail on Each Device Log Whose Stored Artifact Differs From Its Source File in Length or Hash.
pub fn artifacts(recorder: &Recorder, sources: &Path, stored: &[ArtifactMetadata]) -> Value {
    let mut compared = Vec::new();
    let mut logs = Vec::new();
    let listed = fs::read_dir(sources).and_then(|entries| {
        for entry in entries {
            let path = entry?.path();
            if path.extension().is_some_and(|extension| extension == "log") {
                logs.push(path);
            }
        }
        Ok(())
    });
    if let Err(error) = listed {
        recorder.fail("Artifact Mismatch", format!("List Device Logs in {}: {error}", sources.display()));
    }
    logs.sort();
    if logs.is_empty() {
        recorder.fail("Artifact Mismatch", format!("No Device Logs in {}", sources.display()));
    }
    for path in logs {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let (length, sha256) = match digest(&path) {
            Ok(digest) => digest,
            Err(error) => {
                recorder.fail("Artifact Mismatch", format!("{name}: Read Source: {error}"));
                continue;
            }
        };
        let candidates =
            stored.iter().filter(|artifact| artifact.filename.rsplit(['/', '\\']).next() == Some(name.as_str())).collect::<Vec<_>>();
        let matched = candidates.iter().any(|artifact| artifact.size_bytes == length && artifact.sha256.eq_ignore_ascii_case(&sha256));
        let sizes = candidates.iter().map(|artifact| artifact.size_bytes).collect::<Vec<_>>();
        if !matched {
            recorder.fail("Artifact Mismatch", format!("{name}: Stored {sizes:?} B, Source {length} B"));
        }
        compared.push(json!({
            "file": name,
            "source_bytes": length,
            "source_sha256": sha256,
            "stored": candidates.iter().map(|artifact| json!({ "filename": artifact.filename, "bytes": artifact.size_bytes, "sha256": artifact.sha256 })).collect::<Vec<_>>(),
            "matched": matched,
        }));
    }
    json!(compared)
}

/// Fail on Any Read Whose Median Latency in the Run's Last Quarter Exceeds `GROWTH` Times Its First Quarter's.
pub fn growth(recorder: &Recorder, run_s: f64) -> Value {
    let latencies = recorder.latencies();
    let mut labels = BTreeMap::<&str, (Vec<f64>, Vec<f64>)>::new();
    for (label, at, ms) in &latencies {
        // A Failed or Timed-Out Read Counts as the Full Timeout, Never as a Skipped Sample.
        let ms = if ms.is_nan() { READ_TIMEOUT.as_secs_f64() * 1000.0 } else { *ms };
        let windows = labels.entry(label).or_default();
        if *at < run_s / 4.0 {
            windows.0.push(ms);
        } else if *at >= run_s * 0.75 && *at <= run_s {
            windows.1.push(ms);
        }
    }
    let mut table = serde_json::Map::new();
    for (label, (mut early, mut late)) in labels {
        if early.len() < 3 || late.len() < 3 {
            continue;
        }
        let (Some(early_ms), Some(late_ms)) = (median(&mut early), median(&mut late)) else { continue };
        let ratio = late_ms / early_ms.max(f64::EPSILON);
        if ratio > GROWTH {
            recorder.fail("Latency Growth", format!("{label}: Median {early_ms:.0} ms Early, {late_ms:.0} ms Late (x{ratio:.1})"));
        }
        table.insert(label.to_owned(), json!({ "early_ms": early_ms, "late_ms": late_ms, "ratio": ratio }));
    }
    Value::Object(table)
}

/// Fail When the WAL's Largest Size in the Run's Last Quarter Exceeds `WAL_SLACK` Times the Host's Limit.
pub fn wal(recorder: &Recorder, samples: &[Sample], run_s: f64) -> Value {
    // A Database the Probes Never Found Would Read as a WAL of Zero Bytes and Always Pass.
    if samples.iter().all(|sample| sample.database_bytes == 0) {
        recorder.fail("WAL Unmeasured", "The Probes Found No Database in the Host's Root");
    }
    let limit = storage_defaults().wal_bytes;
    let late = samples.iter().filter(|sample| sample.elapsed_s >= run_s * 0.75).map(|sample| sample.wal_bytes).max().unwrap_or_default();
    if late > limit * WAL_SLACK {
        recorder.fail("WAL Growth", format!("Largest WAL {} MB in the Last Quarter, Limit {} MB", late >> 20, limit >> 20));
    }
    json!({ "late_max_bytes": late, "limit_bytes": limit, "slack": WAL_SLACK })
}

/// The Named Failures, Passing Only When There Are None.
pub fn summary(observed: &Observed) -> Value {
    let failures = observed
        .failures
        .iter()
        .map(|(reason, failure)| json!({ "reason": reason, "count": failure.count, "first_s": failure.first_s, "detail": failure.detail }))
        .collect::<Vec<_>>();
    json!({ "passed": failures.is_empty(), "growth_limit": GROWTH, "rate_floor": RATE_FLOOR, "failures": failures })
}

/* === Private Functions === */

fn median(values: &mut [f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    Some(values[values.len() / 2])
}

/// Length and SHA-256 of a File, Streamed So a Large Log Never Sits in Memory.
fn digest(path: &Path) -> std::io::Result<(u64, String)> {
    let mut file = fs::File::open(path)?;
    let (mut hasher, mut buffer, mut length) = (Sha256::new(), [0_u8; 64 * 1024], 0);
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok((length, hex(&hasher.finalize())));
        }
        hasher.update(&buffer[..read]);
        length += read as u64;
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_device_logs_fail_the_artifact_verdict() {
        let sources = tempfile::tempdir().unwrap();
        fs::write(sources.path().join("device.log"), b"line\n").unwrap();
        fs::create_dir(sources.path().join("unreadable.log")).unwrap();
        let stored = ArtifactMetadata {
            filename: "device.log".into(),
            size_bytes: 5,
            sha256: hex(&Sha256::digest(b"line\n")),
            ..Default::default()
        };
        let recorder = Recorder::new(std::time::Instant::now());
        let compared = artifacts(&recorder, sources.path(), &[stored]);
        assert_eq!(compared[0]["matched"], true);
        let failures = recorder.take().failures;
        assert!(failures["Artifact Mismatch"].detail.starts_with("unreadable.log: Read Source"));
    }
}
