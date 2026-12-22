// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

mod projection;
pub use projection::Projection;

use crate::{
    client,
    connection::{ConnectionSession, host},
    native_session::{DesktopSession, DesktopSessionSnapshot},
    route::Route,
};
use dokime_client_internal::{BackendOverviewWatchOptions, RuntimeShellSnapshot};
use gpui_kit::*;
use std::time::Duration;

pub struct Session {
    pub inbox: Entity<crate::notifications::Inbox>,
    pub desktop: DesktopSession,
    pub status: DesktopSessionSnapshot,
    pub client: Option<host::Session>,
    pub runtime: Option<RuntimeShellSnapshot>,
    pub stale: bool,
    /// The last backend this session reached; views keep their data across reconnects to it.
    pub backend: Option<String>,
    watch: Option<Task<()>>,
    _status: Task<()>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Connection,
    Runtime,
    Library,
    Settings,
}
impl EventEmitter<Change> for Session {}
impl EventEmitter<Route> for Session {}
impl EventEmitter<crate::notifications::Notice> for Session {}

impl Session {
    pub fn new(
        desktop: DesktopSession, connection: ConnectionSession, inbox: Entity<crate::notifications::Inbox>, cx: &mut Context<Self>,
    ) -> Self {
        let mut updates = desktop.subscribe_status();
        let status = desktop.status();
        let task = cx.spawn(async move |this, cx| {
            while updates.changed().await.is_ok() {
                let status = updates.borrow_and_update().clone();
                if this
                    .update(cx, |this, cx| {
                        let changed = this.status.connection.generation != status.connection.generation;
                        this.status = status;
                        if let Some(backend) = &this.status.connection.backend {
                            this.backend = Some(backend.backend_id.clone());
                        }
                        let lease = connection.lease(&this.status.connection.generation).ok();
                        if changed || lease.is_some() != this.client.is_some() {
                            this.watch = None;
                            this.client = lease.map(|lease| lease.client());
                            this.runtime = None;
                            this.stale = true;
                            this.follow(cx);
                            cx.emit(Change::Connection);
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            desktop,
            status,
            inbox,
            client: None,
            runtime: None,
            stale: true,
            backend: None,
            watch: None,
            _status: task,
        }
    }

    pub fn navigate(&mut self, route: Route, cx: &mut Context<Self>) {
        cx.emit(route);
    }

    pub fn invalidate(&mut self, change: Change, cx: &mut Context<Self>) {
        cx.emit(change);
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let Some(host) = self.client.clone() else { return };
        self.watch = Some(client::follow(
            cx,
            async move {
                let context = host.call_options().map_err(|e| tonic::Status::internal(e.to_string()))?;
                host.client().backend.overview.watch_with(BackendOverviewWatchOptions { at: None, context }).await
            },
            |this, result, cx| {
                let frame = match result {
                    Ok(Some(frame)) if frame.resync_required.is_none() => frame,
                    other => {
                        let immediate = matches!(other,Err(ref e) if e.code()==tonic::Code::DeadlineExceeded);
                        if !immediate {
                            if !this.stale {
                                cx.emit(crate::notifications::Notice {
                                    title: "Connection Interrupted".into(),
                                    message: "Showing the last available data while Dokime reconnects.".into(),
                                    details: other.err().map(|error| crate::client::reason(&error).into()),
                                    tone: crate::notifications::Tone::Warning,
                                });
                            }
                            this.stale = true;
                            cx.notify();
                        }
                        this.watch = Some(cx.spawn(async move |this, cx| {
                            if !immediate {
                                cx.background_executor().timer(Duration::from_secs(1)).await;
                            }
                            let _ = this.update(cx, |this, cx| this.follow(cx));
                        }));
                        return;
                    }
                };
                if let Some(snapshot) = frame.overview {
                    let changed = frame.opening
                        || this.stale
                        || this.runtime.as_ref().is_none_or(|old| old.observed_cursor != snapshot.observed_cursor);
                    this.stale = snapshot.shutting_down;
                    this.runtime = Some(snapshot);
                    if changed {
                        cx.emit(Change::Runtime);
                    }
                    cx.notify();
                }
            },
        ));
    }
}
