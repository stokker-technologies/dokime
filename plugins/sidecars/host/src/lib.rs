/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Host Telemetry: Demand-Driven System, Network, CPU, Wi-Fi and Bluetooth Collections With Host Controls

/* === Modules === */

pub mod adapters;
pub mod collectors;
pub mod controls;
pub mod domain;
pub mod journal;
pub mod platform;
pub mod power;
pub mod settings;
pub mod streams;
pub mod traceability;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::sync::Arc;

// Third Party Imports

// Local Imports
use dokime::operations::Context;
use dokime::plugin::{Lifecycle, Plugin, State};
use dokime::{Declarations, Result};

/* === Constants === */

pub const IDENTIFIER: &str = "host";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Plugin State: One Value per Area; Collection State Lives Only While a Collection Has a Listener.
#[derive(Default)]
pub struct Host {
    pub system: collectors::system::Collector,
    pub network: collectors::network::Collector,
    pub cpu: collectors::cpu::Collector,
    pub wifi: collectors::wifi::Collector,
    pub bluetooth: collectors::bluetooth::Collector,
    pub controls: controls::State,
    pub adapters: adapters::State,
    pub power: power::State,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Compose the Plugin-Wide Streams, Observers, Operations and Settings of Every Area.
pub fn plugin() -> Result<Plugin> {
    let host = Arc::new(Host::default());
    let (load, load_operations) = streams::cpu::catalog()?;
    let streams = [
        streams::system::catalog(host.clone())?,
        streams::network::catalog(host.clone())?,
        load,
        streams::wifi::catalog(host.clone())?,
        streams::bluetooth::catalog(host.clone())?,
    ];
    let operations = [load_operations, controls::catalog()?, adapters::catalog()?, power::catalog()?];
    Ok(Plugin {
        id: IDENTIFIER.into(),
        initialize: Some(Lifecycle::new(initialize)),
        settings: settings::catalog(),
        streams: streams.into_iter().flatten().collect(),
        operations: operations.into_iter().flatten().collect(),
        state: State::new(host),
        traceability: Some(traceability::contribution()),
        ..Plugin::of::<Host>(env!("CARGO_PKG_VERSION"))
    })
}

/// The Frozen Catalog the Host Admits, Without Opening a Socket.
pub fn declarations() -> Result<Declarations> {
    plugin()?.declarations()
}

/* === Private Functions === */

/// Refuse a Misconfigured Plugin When It Connects, Then Restore Every Control State a Previous Run Left Outstanding.
async fn initialize(ctx: &Context) -> Result<()> {
    settings::validate(ctx).await?;
    controls::restore(ctx).await
}

/* === Tests === */
