/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Evidence Samples List

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::num::NonZeroUsize;

// Third Party Imports
use harmos_protocol::model::ReadCut;
use prost::Message;
use sha2::{Digest, Sha256};

// Local Imports
use crate::{Error, Result, host::Context};
use dokime_protocol::host::evidence::SamplesListRequest;
use dokime_protocol::host::evidence::SamplesListResponse;
use dokime_protocol::model::origin;
use dokime_storage::{ExecutionSnapshot, SampleWindow};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.evidence.Samples/List";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: SamplesListRequest) -> Result<SamplesListResponse> {
    crate::host::complete(ID, context.settings.read_timeout, async { read_page(context, request, None) }).await
}

/// One Page of the Selection at Its Cut; After a Cut a Watch Completed, Only the Samples Beyond It.
pub(crate) fn read_page(context: &Context, request: SamplesListRequest, after: Option<&ReadCut>) -> Result<SamplesListResponse> {
    let identifier = crate::host::projection::execution_scope(request.scope.as_ref())?;
    let store = context.host.store();
    let cut = store.metadata(identifier)?;
    let page = request.page.clone().unwrap_or_default();
    let supplied = request
        .at
        .as_ref()
        .map(|cut| {
            if cut.positions.len() != 1 || !cut.revisions.is_empty() {
                return Err(Error::Invalid("List Samples: Supply Its Returned Execution Cut".into()));
            }
            Ok(&cut.positions[0])
        })
        .transpose()?;
    let position = store.resource_value(identifier, "progress", supplied)?.resolved_at;
    let floor = match after.map(|after| after.positions.as_slice()) {
        None => 0,
        Some([completed]) if completed.history == position.history && completed.sequence <= position.sequence => completed.sequence,
        Some(_) => return Err(Error::Precondition("Watch Samples: A Retained History Was Removed; Resynchronize".into())),
    };
    let mut cut = cut;
    cut.frontier = position.sequence;
    let resolved_at = ReadCut {
        positions: vec![position],
        revisions: Vec::new(),
    };
    if !page.page_token.is_empty() && request.at.is_none() {
        return Err(Error::Invalid("List Samples: Continue with the Returned Read Cut".into()));
    }
    let maximum = if page.max_bytes == 0 {
        context.settings.message_bytes
    } else {
        usize::try_from(page.max_bytes).unwrap_or(usize::MAX).min(context.settings.message_bytes)
    };
    let mut selected = request.clone();
    selected.page = None;
    selected.at = None;
    let binding = format!(
        "{}{}",
        crate::host::views::hex(&crate::host::paging::bytes(&selected)),
        crate::host::views::hex(&Sha256::digest(resolved_at.encode_to_vec()))
    );
    let mut cursor = 0;
    if !page.page_token.is_empty() {
        let (key, token) =
            page.page_token.split_once('/').ok_or_else(|| Error::Invalid("List Samples: Supply the Returned Page Token".into()))?;
        cursor = token.parse().map_err(|_| Error::Invalid("List Samples: Supply the Returned Page Position".into()))?;
        if key != binding || cursor > cut.frontier {
            return Err(Error::Invalid("List Samples: Keep the Same Cut and Selection".into()));
        }
    }
    let start_ns = request
        .between
        .as_ref()
        .and_then(|window| window.start.as_ref())
        .map(crate::resources::timestamp_ns)
        .transpose()?
        .unwrap_or(i64::MIN);
    let end_ns = request
        .between
        .as_ref()
        .and_then(|window| window.end.as_ref())
        .map(crate::resources::timestamp_ns)
        .transpose()?
        .unwrap_or(i64::MAX);
    if start_ns > end_ns {
        return Err(Error::Invalid("List Samples: Choose Increasing Source-Time Bounds".into()));
    }
    let streams = store
        .stream_names(identifier)?
        .into_iter()
        .filter(|stream| {
            request.streams.is_empty() || request.streams.iter().any(|pattern| crate::host::evidence::selection::matches(pattern, stream))
        })
        .collect::<Vec<_>>();
    let limit = crate::host::projection::limit(page.page_size, context.settings.page_items);
    let (step_after, through) = store.step_range(
        identifier,
        request.scope.as_ref().and_then(|scope| scope.step_id.as_deref()).unwrap_or_default(),
        cut.frontier,
    )?;
    let source = match cut.execution.origin.as_ref().and_then(|origin| origin.kind.as_ref()) {
        Some(origin::Kind::PluginRun(run)) => run.plugin.clone(),
        _ => "import".into(),
    };
    let source_matches =
        request.sources.is_empty() || request.sources.iter().any(|pattern| crate::host::evidence::selection::matches(pattern, &source));
    let version_matches = request.versions.is_empty() || request.versions.contains(&1);
    let scope_matches =
        request.scope.as_ref().is_none_or(|scope| scope.cycle_id.as_ref().is_none_or(|cycle| cycle == &cut.execution.cycle));
    let mut samples = if streams.is_empty() || !source_matches || !version_matches || !scope_matches {
        Vec::new()
    } else {
        store.sample_window(SampleWindow {
            execution: identifier,
            streams: &streams,
            fields: &request.fields,
            after: cursor.max(step_after).max(floor),
            through,
            start_ns,
            end_ns,
            latest: request.latest,
            limit: NonZeroUsize::new(limit + 1).unwrap(),
        })?
    };
    let mut more = !request.latest && samples.len() > limit;
    if samples.len() > limit {
        if request.latest {
            samples.remove(0);
        } else {
            samples.truncate(limit);
        }
    }
    let positions = samples.iter().map(|sample| sample.position).collect::<Vec<_>>();
    let catalog = store.frozen_catalog(&cut.execution.catalog)?;
    let snapshot = ExecutionSnapshot {
        execution: cut.execution,
        state: cut.state,
        seal: cut.seal,
        samples,
        evidence: Vec::new(),
    };
    let mut samples = crate::host::projection::samples(&snapshot, &catalog, &[], None)?;
    for sample in &mut samples {
        sample.source = source.clone();
        if let Some(scope) = &mut sample.scope {
            scope.step_id = request.scope.as_ref().and_then(|selected| selected.step_id.clone());
        }
        // Rows Read Only the Selected Fields, So Values Drop the Others' Defaults.
        if let Some(values) = &mut sample.values {
            values.values.retain(|key, _| {
                let field = request.fields.is_empty() || request.fields.iter().any(|field| field.split('.').next() == Some(key.as_str()));
                let signal = request.signals.is_empty()
                    || request.signals.iter().any(|pattern| crate::host::evidence::selection::matches(pattern, key));
                field && signal
            });
        }
    }
    // The Reply Holds Its Cut and a Longest Continuation, Then the Samples That Fit in Order; Latest Keeps the Newest.
    let mut response = SamplesListResponse {
        resolved_at: Some(resolved_at),
        next_page_token: format!("{binding}/{}", u64::MAX),
        ..Default::default()
    };
    let mut lengths = samples.iter().map(|sample| prost::encoding::message::encoded_len(1, sample)).collect::<Vec<_>>();
    if request.latest {
        lengths.reverse();
    }
    let kept = lengths
        .iter()
        .scan(response.encoded_len(), |bytes, length| {
            *bytes += length;
            (*bytes <= maximum).then_some(())
        })
        .count();
    if response.encoded_len() > maximum || kept == 0 && !samples.is_empty() {
        return Err(Error::Bound("List Samples: Raise the Reply Byte Bound to Fit One Sample".into()));
    }
    if request.latest {
        samples.drain(..samples.len() - kept);
    } else if kept < samples.len() {
        samples.truncate(kept);
        more = true;
    }
    response.next_page_token = if more { format!("{binding}/{}", positions[samples.len() - 1]) } else { String::new() };
    response.samples = samples;
    Ok(response)
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(SamplesListRequest, SamplesListResponse, context, "dokime.host.v1.evidence", "Samples", "List");
