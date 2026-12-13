/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Shared Stores

/* === Modules === */

/* === Re-Exports === */

pub use crate::wire::plugin::SyncFile;

/* === Imports === */

// Standard Library Imports
use std::{future::Future, pin::Pin, sync::Arc};

// Third Party Imports
use ::harmos::{Visibility, plugin};

// Local Imports
use crate::context::Executions;
use crate::message::Wire;
use crate::operations::{self, Context};
use crate::wire::model::{Metadata, SyncTransport};
use crate::wire::plugin::{
    SyncDeleteRequest, SyncDeleteResponse, SyncListRequest, SyncListResponse, SyncReadRequest, SyncReadResponse, SyncRenameRequest,
    SyncRenameResponse, SyncWriteRequest, SyncWriteResponse,
};
use crate::{Result, authoring, operation};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/// What a Shared Store Returns From Each Call.
pub type SyncFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + 'a>>;

/* === Structs === */

/// A Shared Store the Host Syncs Every Tester's Sealed Executions Through, Shown Under `label`.
pub struct SyncStore {
    pub label: String,
    pub files: Arc<dyn SyncFiles>,
}

/// One Page of Listed Files and the Token That Continues It; Empty Ends the Listing.
pub struct SyncPage {
    pub files: Vec<SyncFile>,
    pub next_page_token: String,
}

/* === Enums === */

/* === Traits === */

/// The Files of a Shared Store.
///
/// Paths are relative and '/'-separated. Each host writes only under its own folder, so a store needs no locks. Writing
/// at offset 0 starts a file again; `finish` makes its whole content visible to `read` and `list`. Renaming replaces the
/// target, and deleting a missing file succeeds.
///
/// Each call carries the invocation's context, so a store reads its settings and secrets as it needs them.
pub trait SyncFiles: Send + Sync + 'static {
    fn write<'a>(&'a self, context: &'a Context, path: &'a str, offset: u64, data: Vec<u8>, finish: bool) -> SyncFuture<'a, ()>;
    fn read<'a>(&'a self, context: &'a Context, path: &'a str, offset: u64, max_bytes: u32) -> SyncFuture<'a, Vec<u8>>;
    fn list<'a>(&'a self, context: &'a Context, prefix: &'a str, page_token: &'a str) -> SyncFuture<'a, SyncPage>;
    fn rename<'a>(&'a self, context: &'a Context, from: &'a str, to: &'a str) -> SyncFuture<'a, ()>;
    fn delete<'a>(&'a self, context: &'a Context, path: &'a str) -> SyncFuture<'a, ()>;
}

/* === Implementations === */

impl SyncStore {
    /// Register the Store's Operations, Callable Only by the Host, and Declare Them for Sync.
    pub(crate) fn register(self, plugin_id: &str, shared: Executions, mut inner: plugin::Plugin) -> Result<plugin::Plugin> {
        let action = |name: &str| authoring::plugin_member(plugin_id, &format!("sync.{name}"));
        let transport = SyncTransport {
            metadata: Some(Metadata {
                identifier: action("store"),
                label: self.label,
                ..Default::default()
            }),
            write: action("write"),
            read: action("read"),
            list: action("list"),
            rename: action("rename"),
            delete: action("delete"),
        };
        let files = self.files;
        let (store, executions, identifier) = (files.clone(), shared.clone(), transport.write.clone());
        inner = inner.register(|registrar| {
            registrar.register(operation::wire(
                identifier,
                Visibility::Protected,
                async move |transport: &plugin::Context, Wire(request): Wire<SyncWriteRequest>| {
                    store
                        .write(
                            &operations::Context::invocation(transport, &executions)?,
                            &request.path,
                            request.offset,
                            request.data,
                            request.finish,
                        )
                        .await?;
                    Ok(Wire(SyncWriteResponse {}))
                },
            ))
        })?;
        let (store, executions, identifier) = (files.clone(), shared.clone(), transport.read.clone());
        inner = inner.register(|registrar| {
            registrar.register(operation::wire(
                identifier,
                Visibility::Protected,
                async move |transport: &plugin::Context, Wire(request): Wire<SyncReadRequest>| {
                    Ok(Wire(SyncReadResponse {
                        data: store
                            .read(
                                &operations::Context::invocation(transport, &executions)?,
                                &request.path,
                                request.offset,
                                request.max_bytes,
                            )
                            .await?,
                    }))
                },
            ))
        })?;
        let (store, executions, identifier) = (files.clone(), shared.clone(), transport.list.clone());
        inner = inner.register(|registrar| {
            registrar.register(operation::wire(
                identifier,
                Visibility::Protected,
                async move |transport: &plugin::Context, Wire(request): Wire<SyncListRequest>| {
                    let page =
                        store.list(&operations::Context::invocation(transport, &executions)?, &request.prefix, &request.page_token).await?;
                    Ok(Wire(SyncListResponse {
                        files: page.files,
                        next_page_token: page.next_page_token,
                    }))
                },
            ))
        })?;
        let (store, executions, identifier) = (files.clone(), shared.clone(), transport.rename.clone());
        inner = inner.register(|registrar| {
            registrar.register(operation::wire(
                identifier,
                Visibility::Protected,
                async move |transport: &plugin::Context, Wire(request): Wire<SyncRenameRequest>| {
                    store.rename(&operations::Context::invocation(transport, &executions)?, &request.from, &request.to).await?;
                    Ok(Wire(SyncRenameResponse {}))
                },
            ))
        })?;
        let (store, executions, identifier) = (files, shared, transport.delete.clone());
        inner = inner.register(|registrar| {
            registrar.register(operation::wire(
                identifier,
                Visibility::Protected,
                async move |transport: &plugin::Context, Wire(request): Wire<SyncDeleteRequest>| {
                    store.delete(&operations::Context::invocation(transport, &executions)?, &request.path).await?;
                    Ok(Wire(SyncDeleteResponse {}))
                },
            ))
        })?;
        inner.register(|registrar| registrar.register(plugin::Contribution(Wire(transport))))
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
