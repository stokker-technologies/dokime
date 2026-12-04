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

impl Sampling for StateObserver {
    type Row = ResourceState;
    const IDENTIFIER: Option<&'static str> = Some("state");
    const LABEL: Option<&'static str> = Some("Resource State");
}

impl Observer for StateObserver {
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
    let template = Template::of::<()>()
        .identifier("case")
        .label("Resource Lifetime")
        .initialize(async |ctx: &Context| {
            ctx.set(Device(ctx.plugin::<Signals>()?.dropped.clone()));
            Ok(())
        })
        .uses_observer::<StateObserver>();
    let ready = Operation::new("resources.observer_ready", dokime::Visibility::Protected, async |ctx: &operations::Context, _: ()| {
        ctx.plugin::<Signals>()?.entered.notified().await;
        Ok(())
    });
    let release = Operation::new("resources.release_observer", dokime::Visibility::Protected, async |ctx: &operations::Context, _: ()| {
        ctx.plugin::<Signals>()?.released.notify_one();
        Ok(())
    });
    Plugin::of::<()>("1.0.0")
        .identifier("resources")
        .state(Signals::default())
        .observer::<StateObserver>()
        .suite(Suite::of::<()>().identifier("resources.resources").label("Resources").template(template))
        .operation(ready)
        .operation(release)
        .run()
}

/* === Tests === */
