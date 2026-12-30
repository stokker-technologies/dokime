// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use gpui_kit::{App, Context, Global, Task};
use harmos::sdk::client::Watching;
use tokio::{
    runtime::{Handle, Runtime},
    sync::mpsc,
};
use tonic::Status;

struct HostRuntime(Runtime);
impl Global for HostRuntime {}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(HostRuntime(Runtime::new().expect("start host runtime")));
}

/// What an error tells the user: its message without the names of the operations it passed through.
pub(crate) fn reason(error: &Status) -> &str {
    let mut reason = error.message();
    while let Some((head, rest)) = reason.split_once(": ") {
        let named = head.strip_prefix("Call ").or_else(|| head.strip_prefix("operation "));
        let id = named.unwrap_or(head).trim_end_matches(" failed").trim_matches('`');
        let dotted = id.contains('.') && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/'));
        if !dotted || named.is_none() && !id.starts_with("dokime.host.") && !id.starts_with("storage.") {
            break;
        }
        reason = rest;
    }
    reason
}

pub fn unary<T: 'static, R: Send + 'static>(
    cx: &Context<T>, call: impl Future<Output = R> + Send + 'static, deliver: impl FnOnce(&mut T, R, &mut Context<T>) + 'static,
) -> Task<()> {
    let mut replies = forward(cx.global::<HostRuntime>().0.handle(), move |tx| async move {
        let _ = tx.send(call.await).await;
    });
    cx.spawn(async move |view, cx| {
        if let Some(reply) = replies.recv().await {
            let _ = view.update(cx, |view, cx| deliver(view, reply, cx));
        }
    })
}

pub fn follow<T: 'static, R: Send + 'static>(
    cx: &Context<T>, open: impl Future<Output = Result<Watching<R>, Status>> + Send + 'static,
    mut deliver: impl FnMut(&mut T, Result<Option<R>, Status>, &mut Context<T>) + 'static,
) -> Task<()> {
    let mut replies = forward(cx.global::<HostRuntime>().0.handle(), move |tx| async move {
        let mut watch = match crate::connection::host::Watch::open(open).await {
            Ok(watch) => watch,
            Err(error) => {
                let _ = tx.send(Err(error)).await;
                return;
            }
        };
        loop {
            let reply = watch.next().await;
            let finished = !matches!(reply, Ok(Some(_)));
            if tx.send(reply).await.is_err() || finished {
                break;
            }
        }
    });
    cx.spawn(async move |view, cx| {
        while let Some(reply) = replies.recv().await {
            if view.update(cx, |view, cx| deliver(view, reply, cx)).is_err() {
                break;
            }
        }
    })
}

fn forward<R: Send + 'static, F: Future<Output = ()> + Send + 'static>(
    runtime: &Handle, run: impl FnOnce(mpsc::Sender<R>) -> F,
) -> mpsc::Receiver<R> {
    let (tx, rx) = mpsc::channel(1);
    let work = run(tx.clone());
    runtime.spawn(async move {
        // The view can close while a host call or an idle watch is pending.
        tokio::select! {
            biased;
            _ = tx.closed() => {},
            _ = work => {},
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_names_no_operation() {
        let shown = |message: &str| reason(&Status::internal(message)).to_owned();
        assert_eq!(shown("Call dokime.host.v1.Files/Get: dokime.host.v1.Files/Get: Select a File: Try Again"), "Select a File: Try Again");
        let expired = "Call cycles.seal: operation dokime.host.v1.Cycles/Seal: dokime.host.v1.Cycles/Seal: Operation Deadline Expired";
        assert_eq!(shown(expired), "Operation Deadline Expired");
        assert_eq!(shown("storage.get_file_bytes: operation `storage.get_file_bytes` failed: Disk Full"), "Disk Full");
        assert_eq!(shown("Call Maintenance: Door Open"), "Call Maintenance: Door Open");
        assert_eq!(shown("trace.bin: Too Large"), "trace.bin: Too Large");
        assert_eq!(shown("Seal Cycle: Wait for Execution 2 to Seal"), "Seal Cycle: Wait for Execution 2 to Seal");
    }

    #[tokio::test]
    async fn dropping_receiver_cancels_pending_call() {
        let (send, receive) = tokio::sync::oneshot::channel::<()>();
        let mut replies = forward(&Handle::current(), move |tx| async move {
            let _send = send;
            tx.send(()).await.unwrap();
            std::future::pending::<()>().await
        });
        assert_eq!(replies.recv().await, Some(()));
        drop(replies);
        assert!(receive.await.is_err());
    }

    #[tokio::test]
    async fn replies_keep_host_order() {
        let mut replies = forward(&Handle::current(), |tx| async move {
            for value in [3, 1, 2] {
                tx.send(value).await.unwrap();
            }
        });
        let mut received = Vec::new();
        while let Some(value) = replies.recv().await {
            received.push(value);
        }
        assert_eq!(received, [3, 1, 2]);
    }
}
