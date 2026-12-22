/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution Resource Lifetime Proof

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

// Third Party Imports
use tokio::sync::Notify;

// Local Imports
use dokime::operations;
use dokime::prelude::*;
use dokime::templates::Context;
use dokime_rust_stories::ResourceState;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

struct Device(Arc<AtomicU64>);

/// Signals Shared by the Observer and the Operations That Pace Its Device Read.
#[derive(Default)]
struct Signals {
    entered: Notify,
    released: Notify,
    dropped: Arc<AtomicU64>,
}

/// Reads the Execution's Device Before and After Cleanup Releases It.
#[derive(Default)]
struct StateObserver;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Schedule for StateObserver {}

impl Observer for StateObserver {
    type Streams = ResourceState;

    async fn sample(&mut self, ctx: &operations::Context) -> Result<ResourceState> {
        let signals = ctx.plugin::<Signals>()?;
        let before = ctx.get::<Device>().is_ok();
        signals.entered.notify_one();
        signals.released.notified().await;
        Ok(ResourceState {
            before,
            present: ctx.get::<Device>().is_ok(),
            dropped: signals.dropped.load(Ordering::SeqCst),
        })
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn main() -> Result<()> {
    let template = Template {
        identifier: "case".into(),
        label: "Resource Lifetime".into(),
        initialize: Some(Handler::new(async |ctx: &Context| {
            ctx.set(Device(ctx.plugin::<Signals>()?.dropped.clone()));
            Ok(())
        })),
        observers: vec![ObserverType::of::<StateObserver>()],
        ..Template::of::<()>()
    };
    let ready = Operation::new("resources.observer_ready", dokime::Visibility::Protected, async |ctx: &operations::Context, _: ()| {
        ctx.plugin::<Signals>()?.entered.notified().await;
        Ok(())
    });
    let release = Operation::new("resources.release_observer", dokime::Visibility::Protected, async |ctx: &operations::Context, _: ()| {
        ctx.plugin::<Signals>()?.released.notify_one();
        Ok(())
    });
    let suite = Suite {
        identifier: "resources.resources".into(),
        label: "Resources".into(),
        templates: vec![template],
        ..Suite::of::<()>()
    };
    Plugin {
        identifier: "resources".into(),
        label: "Resources".into(),
        state: State::new(Signals::default()),
        suites: vec![suite],
        operations: vec![ready, release],
        ..Plugin::of::<()>("1.0.0")
    }
    .run()
}

/* === Tests === */
