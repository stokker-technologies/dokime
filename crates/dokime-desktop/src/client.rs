// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use gpui_kit::{App, Context, Global, Task};
use harmos::client::Watching;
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
    mut deliver: impl FnMut(&mut T, Result<R, Status>, &mut Context<T>) + 'static,
) -> Task<()> {
    let mut replies = forward(cx.global::<HostRuntime>().0.handle(), move |tx| async move {
        let mut watch = match open.await {
            Ok(watch) => watch,
            Err(error) => {
                let _ = tx.send(Err(error)).await;
                return;
            }
        };
        let opened = std::time::Instant::now();
        loop {
            let reply = watch.next().await.transpose().unwrap_or_else(|| Err(Status::unavailable("Stream ended")));
            // A watch the host ends at its deadline reads as expired, so watchers reopen it quietly.
            let reply = match reply {
                Err(status) if status.code() != tonic::Code::DeadlineExceeded && crate::connection::host::expired(opened) => {
                    Err(Status::deadline_exceeded(format!("Watch Expired: {}", status.message())))
                }
                reply => reply,
            };
            let failed = reply.is_err();
            if tx.send(reply).await.is_err() || failed {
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
