/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Retained Resource Views and Mutation Receipts

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::VecDeque;
use std::future::Future;
use std::sync::{Arc, Mutex};

// Third Party Imports
use harmos_protocol::model::{PageRequest, ReadCut, Receipt, ResourceRevision};
use harmos_runtime::storage::Identifier;
use prost::Message;
use sha2::{Digest, Sha256};

// Local Imports
use crate::host::projection;
use crate::{Error, Result, host::Context};

/* === Constants === */

/// Views Held by This Host at Once; Each New One Forgets the Least Recently Used, So Live Reads Never Grow Memory With a Run.
///
/// Every `at` read renews its view, so a long paged read (a report freeze) keeps it while live refreshes rotate the rest.
pub const RETAINED_VIEWS: usize = 128;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The Encoded Views This Host Holds in Memory, Least Recently Used First; Reads Never Write Them to Storage, So a
/// Restart Forgets Them and Their Cuts Ask to Resynchronize.
#[derive(Default)]
pub struct Retained(Mutex<VecDeque<(String, Arc<[u8]>)>>);

/// A Current Read's Encoded View, Held Only When a Continuation or an `at` Read Must Find It at Its Cut.
pub(crate) struct Unretained {
    key: String,
    payload: Vec<u8>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Retained {
    /// Holds a View as the Most Recent, Forgetting the Least Recently Used Past the Bound.
    fn hold(&self, key: String, payload: Vec<u8>) {
        let Ok(mut retained) = self.0.lock() else { return };
        let held = retained.iter().position(|(saved, _)| *saved == key).and_then(|index| retained.remove(index));
        retained.push_back(held.unwrap_or_else(|| (key, payload.into())));
        let excess = retained.len().saturating_sub(RETAINED_VIEWS);
        retained.drain(..excess);
    }

    /// The View Held Under `key`, Renewed So Its Remaining Pages Find It.
    fn get(&self, key: &str) -> Option<Arc<[u8]>> {
        let mut retained = self.0.lock().ok()?;
        let used = retained.iter().position(|(saved, _)| saved == key).and_then(|index| retained.remove(index))?;
        let payload = Arc::clone(&used.1);
        retained.push_back(used);
        Some(payload)
    }
}

impl Unretained {
    /// Hold the View, So Its Cut Serves Continuations and `at` Reads.
    pub(crate) fn retain(self, context: &Context) {
        context.views.hold(self.key, self.payload);
    }
}

/* === Public Functions === */

pub(crate) async fn read<T: Message + Default>(
    context: &Context, scope: Identifier, resource: &str, at: Option<&ReadCut>, current: impl Future<Output = Result<T>>,
) -> Result<(T, ReadCut)> {
    let (value, cut, view) = resolve(context, scope, resource, at, |_| current).await?;
    if let Some(view) = view {
        view.retain(context);
    }
    Ok((value, cut))
}

/// The View Held at `at`, or the Current Value With the Cut Naming It and Its View, Not Yet Held; a Cut Whose View
/// This Host No Longer Holds Asks Its `at` Read to Resynchronize.
pub(crate) async fn resolve<T: Message + Default, F: Future<Output = Result<T>>>(
    context: &Context, scope: Identifier, resource: &str, at: Option<&ReadCut>, current: impl FnOnce(usize) -> F,
) -> Result<(T, ReadCut, Option<Unretained>)> {
    let store = context.host.store();
    let name = format!("{}/{}:{scope}/{resource}", store.identity(), scope.as_str().len());
    if let Some(at) = at {
        let position_matches = at.positions.len() == 1;
        let revision_matches = at.revisions.len() == 1 && at.revisions[0].name == name;
        if !position_matches || !revision_matches {
            return Err(Error::Invalid("Read View: Supply Its Returned Cut".into()));
        }
        {
            let (reader, _cancellation) = store.read_session()?;
            reader.evidence_position(at.positions.first())?;
        }
        let Some(saved) = context.views.get(&format!("view:{name}:{}", hex(&at.revisions[0].revision))) else {
            tracing::debug!(resource, "Retained View Is Unavailable");
            return Err(Error::Precondition("Read View: Retained View Is Unavailable; Resynchronize".into()));
        };
        return Ok((T::decode(&*saved)?, at.clone(), None));
    }
    // The Revision Has a Fixed Width, So Readers Can Budget the Reply Before Producing It.
    let mut cut = ReadCut {
        positions: vec![store.evidence_position(None)?],
        revisions: vec![ResourceRevision { name, revision: vec![0; 32] }],
    };
    let value = current(cut.encoded_len()).await?;
    let payload = {
        let span = if resource.starts_with("plots/") { tracing::debug_span!("plot.encode") } else { tracing::Span::none() };
        let _entered = span.enter();
        value.encode_to_vec()
    };
    let revision = &mut cut.revisions[0];
    revision.revision.copy_from_slice(&Sha256::digest(&payload));
    let view = Unretained {
        key: format!("view:{}:{}", revision.name, hex(&revision.revision)),
        payload,
    };
    Ok((value, cut, Some(view)))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn receipt(context: &Context, request_id: &str) -> Result<Receipt> {
    if request_id.is_empty() {
        return Err(Error::Invalid("Mutate Resource: Supply a Nonempty Request ID".into()));
    }
    let position = context.host.store().evidence_position(None)?;
    Ok(Receipt {
        request_id: request_id.into(),
        accepted_at: Some(position.clone()),
        durable_at: Some(position),
        completed: true,
    })
}

pub(crate) fn continuation(page: Option<&PageRequest>, at: Option<&ReadCut>) -> Result<()> {
    if page.is_some_and(|page| !page.page_token.is_empty()) && at.is_none() {
        return Err(Error::Invalid("List Resource: Continue with the Returned Cut".into()));
    }
    Ok(())
}

pub(crate) fn offset(token: &str, cut: &ReadCut) -> Result<usize> {
    if token.is_empty() {
        return Ok(0);
    }
    let (identity, offset) = token.split_once(':').ok_or_else(|| Error::Invalid("Read Resource: Use the Returned Page Token".into()))?;
    if identity != hex(&Sha256::digest(cut.encode_to_vec())) {
        return Err(Error::Invalid("Read Resource: Continue the Same Selection and Cut".into()));
    }
    offset.parse().map_err(|_| Error::Invalid("Read Resource: Use the Returned Page Token".into()))
}

pub(crate) fn token(offset: usize, cut: &ReadCut) -> String {
    format!("{}:{offset}", hex(&Sha256::digest(cut.encode_to_vec())))
}

/// Reserve the Cut, Continuation and Collection Summary Before Rows.
pub(crate) fn page_bytes(page: Option<&PageRequest>, maximum: usize, cut_bytes: usize) -> usize {
    let bytes = page.filter(|page| page.max_bytes != 0).map_or(maximum, |page| (page.max_bytes as usize).min(maximum));
    bytes.saturating_sub(cut_bytes + 512)
}

pub(crate) fn page<T: Message>(
    rows: impl IntoIterator<Item = T, IntoIter: ExactSizeIterator>, cut: &ReadCut, page: Option<&PageRequest>, maximum: usize,
    maximum_bytes: usize,
) -> Result<(Vec<T>, String)> {
    let rows = rows.into_iter();
    let start = offset(page.map_or("", |page| page.page_token.as_str()), cut)?;
    if start > rows.len() {
        return Err(Error::Invalid("List Resource: Continue Within the Returned View".into()));
    }
    let limit = projection::limit(page.map_or(0, |page| page.page_size), maximum);
    let bytes = page_bytes(page, maximum_bytes, cut.encoded_len());
    let mut retained = 0usize;
    let total = rows.len();
    let mut selected = Vec::new();
    for row in rows.skip(start).take(limit) {
        let size = row.encoded_len() + 12;
        if retained.saturating_add(size) > bytes {
            if selected.is_empty() {
                return Err(Error::Invalid("List Resource: One Row Exceeds the Requested Byte Bound".into()));
            }
            break;
        }
        retained += size;
        selected.push(row);
    }
    let next = start + selected.len();
    Ok((selected, if next < total { token(next, cut) } else { String::new() }))
}

/* === Private Functions === */

/* === Tests === */

#[cfg(test)]
mod tests {
    #[test]
    fn used_views_outlive_the_rotation() {
        let retained = super::Retained::default();
        retained.hold("first".into(), vec![1]);
        for index in 1..super::RETAINED_VIEWS {
            retained.hold(format!("view-{index}"), vec![2]);
            // A Paged Read Keeps Reading Its View While Live Reads Hold New Ones.
            assert_eq!(retained.get("first").as_deref(), Some(&[1][..]));
        }
        retained.hold("next".into(), vec![3]);
        assert!(retained.get("view-1").is_none() && retained.get("first").is_some());
        // Holding an Already Held View Renews It Instead of Adding It Twice.
        retained.hold("view-2".into(), vec![2]);
        retained.hold("last".into(), vec![4]);
        assert!(retained.get("view-3").is_none() && retained.get("view-2").is_some());
    }
}
