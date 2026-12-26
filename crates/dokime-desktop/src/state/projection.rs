// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{Change, Session, client, host};
use gpui_kit::*;

pub struct Projection<T> {
    pub value: Option<T>,
    pub error: Option<tonic::Status>,
    /// The backend `value` came from: a reconnect to it keeps the value until the next read.
    backend: Option<String>,
    read: Option<Task<()>>,
    pending: bool,
    _changes: Subscription,
}

impl<T: Send + 'static> Projection<T> {
    pub fn load<F: Future<Output = Result<T, tonic::Status>> + Send + 'static>(
        session: &Entity<Session>, changes: &'static [Change], read: impl Fn(host::Session) -> F + Clone + 'static, cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx: &mut Context<Self>| {
            let initial = read.clone();
            let subscription = cx.subscribe(session, move |this, session, change: &Change, cx| {
                if *change == Change::Connection {
                    this.read = None;
                    this.pending = false;
                    if session.read(cx).backend != this.backend {
                        this.value = None;
                        this.error = None;
                    }
                    cx.notify();
                } else if !changes.contains(change) {
                    return;
                }
                if let Some(host) = session.read(cx).client.clone() {
                    this.refresh(host, session.read(cx).backend.clone(), read.clone(), cx);
                }
            });
            let mut this = Self {
                value: None,
                error: None,
                backend: None,
                read: None,
                pending: false,
                _changes: subscription,
            };
            if let Some(host) = session.read(cx).client.clone() {
                this.refresh(host, session.read(cx).backend.clone(), initial, cx);
            }
            this
        })
    }

    pub fn loading(&self) -> bool {
        self.read.is_some()
    }

    fn refresh<F: Future<Output = Result<T, tonic::Status>> + Send + 'static>(
        &mut self, host: host::Session, backend: Option<String>, read: impl Fn(host::Session) -> F + 'static, cx: &mut Context<Self>,
    ) {
        if self.loading() {
            self.pending = true;
            return;
        }
        self.read = Some(client::unary(cx, read(host.clone()), move |this, result, cx| {
            this.read = None;
            match result {
                Ok(value) => {
                    this.value = Some(value);
                    this.backend = backend.clone();
                    this.error = None;
                }
                Err(error) => this.error = Some(error),
            }
            // A change arriving during a read needs exactly one trailing read.
            if std::mem::take(&mut this.pending) {
                this.refresh(host, backend, read, cx);
            }
            cx.notify();
        }));
        cx.notify();
    }
}
