/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Samples a Running Step Measured Itself

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;
use std::sync::Arc;

// Third Party Imports
use prost_types::Timestamp;
use tokio::sync::Mutex;

// Local Imports
use crate::resources::timestamp_ns;
use crate::{Error, Resources, Result};
use dokime_protocol::host::evidence::SamplesAppendRequest;
use dokime_protocol::host::evidence::SamplesAppendResponse;
use dokime_storage::Columns;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.evidence.Samples/Append";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The Streams One Execution's Steps Write, Each Written by One Call at a Time.
#[derive(Default)]
pub struct Writers(HashMap<String, Arc<Mutex<Writer>>>);

/// Where One Stream Stands: Its Rows So Far, Its Last Row's Time and the Last Part It Accepted.
#[derive(Default)]
struct Writer {
    rows: u64,
    last_ns: Option<i64>,
    accepted: Option<(String, SamplesAppendResponse)>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Writers {
    pub fn new(streams: Vec<String>) -> Self {
        Self(streams.into_iter().map(|stream| (stream, Arc::default())).collect())
    }
    /// Wait Until Every Part Already Accepted Has Been Written.
    pub async fn settle(&self) {
        for writer in self.0.values() {
            drop(writer.lock().await);
        }
    }
    /// The Streams No Step Wrote a Row To, by Name.
    pub async fn unwritten(&self) -> Vec<&str> {
        let mut unwritten = Vec::new();
        for (stream, writer) in &self.0 {
            if writer.lock().await.rows == 0 {
                unwritten.push(stream.as_str());
            }
        }
        unwritten.sort_unstable();
        unwritten
    }
}

/* === Public Functions === */

pub async fn handle(resources: &Resources, request: SamplesAppendRequest) -> Result<SamplesAppendResponse> {
    let stream = &request.stream;
    let execution = if request.execution.is_empty() { &resources.execution } else { &request.execution };
    resources.check_action_scope(execution, ID)?;
    let refused = |action: &str| Error::Invalid(format!("Sample Stream {stream}: {action}"));
    if resources.step.is_empty() {
        return Err(refused("Call It From a Step"));
    }
    let writer = resources
        .written
        .0
        .get(stream)
        .ok_or_else(|| refused("List It in streams on the Template and Leave It Without an Observer, So Steps Can Write It"))?;
    let mut writer = writer.clone().lock_owned().await;
    if let Some((accepted, response)) = &writer.accepted
        && *accepted == request.request_id
        && !accepted.is_empty()
    {
        return Ok(*response);
    }
    // A Call That Waited for the Writer May Find Its Run Closed.
    resources.check_action_scope(execution, ID)?;
    let start_ns = place(&request, writer.last_ns, resources.clock.now_ns())?;
    let response = SamplesAppendResponse { start_at: Some(timestamp(start_ns)) };
    let (store, execution) = (resources.store.clone(), execution.to_owned());
    // A Step That Stops or Times Out Never Leaves a Part Half Written.
    let written = tokio::spawn(async move {
        let columns = Columns {
            start_ns,
            interval_ns: request.interval_ns,
            count: request.count as usize,
            values: &request.columns,
        };
        store.append_columns(&execution, &request.stream, writer.rows + 1, columns).await?;
        writer.rows += request.count;
        writer.last_ns = Some(start_ns + ((request.count - 1) * request.interval_ns) as i64);
        writer.accepted = Some((request.request_id, response));
        if request.remaining == request.count {
            store.save_samples(&execution).await?;
        }
        Ok::<_, Error>(())
    });
    written.await.map_err(|source| Error::Unavailable(format!("Sample Stream: {source}")))??;
    Ok(response)
}

/* === Private Functions === */

/// The Time of a Part's First Row, After Checking That All Its Rows Fit the Stream.
fn place(request: &SamplesAppendRequest, last_ns: Option<i64>, now_ns: i64) -> Result<i64> {
    let refused = |action: String| Error::Invalid(format!("Sample Stream {}: {action}", request.stream));
    if request.count == 0 || request.remaining < request.count {
        return Err(refused("Send at Least One Row, and No More Than the Call Holds".into()));
    }
    if request.interval_ns == 0 && request.remaining > 1 {
        return Err(refused("Give the interval Between Rows".into()));
    }
    let interval = i128::from(request.interval_ns);
    let span = i128::from(request.remaining - 1) * interval;
    let start = match &request.start_at {
        Some(start) => {
            let start_ns = timestamp_ns(start)?;
            if let Some(last_ns) = last_ns.filter(|last_ns| start_ns < *last_ns) {
                return Err(refused(format!("Start at or After Its Last Sample, at {}, Not at {start}", timestamp(last_ns))));
            }
            i128::from(start_ns)
        }
        None => {
            let ending_now = i128::from(now_ns) - span;
            last_ns.map_or(ending_now, |last_ns| ending_now.max(i128::from(last_ns) + interval))
        }
    };
    if i64::try_from(start + span).is_err() {
        return Err(refused("Keep Its Samples Before the Year 2262".into()));
    }
    i64::try_from(start).map_err(|_| refused("Keep Its Samples After the Year 1677".into()))
}

fn timestamp(at_ns: i64) -> Timestamp {
    Timestamp {
        seconds: at_ns.div_euclid(1_000_000_000),
        nanos: at_ns.rem_euclid(1_000_000_000) as i32,
    }
}

/* === Tests === */

crate::native::unary!(SamplesAppendRequest, SamplesAppendResponse, resources, "dokime.host.v1.evidence", "Samples", "Append");

#[cfg(test)]
mod tests {
    use super::{SamplesAppendRequest, place, timestamp};

    #[test]
    fn rows_end_now_or_follow_the_last_sample_and_never_go_back() {
        let call = |start: Option<i64>, count| SamplesAppendRequest {
            stream: "bench.waveform".into(),
            start_at: start.map(timestamp),
            interval_ns: 10,
            count,
            remaining: count,
            ..Default::default()
        };
        assert_eq!(place(&call(None, 5), None, 1000).unwrap(), 960);
        assert_eq!(place(&call(None, 5), Some(900), 1000).unwrap(), 960);
        assert_eq!(place(&call(None, 5), Some(995), 1000).unwrap(), 1005);
        assert_eq!(place(&call(Some(995), 5), Some(995), 1000).unwrap(), 995);
        let refused = place(&call(Some(994), 5), Some(995), 1000).unwrap_err().to_string();
        assert!(refused.contains("1970-01-01T00:00:00.000000995Z, Not at 1970-01-01T00:00:00.000000994Z"), "{refused}");
        assert!(place(&SamplesAppendRequest { interval_ns: 0, ..call(None, 2) }, None, 0).is_err());
        assert!(place(&call(Some(i64::MAX - 5), 5), None, 0).is_err());
    }
}
