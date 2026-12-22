/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Host Network Observer: Traffic per Sample and One Row per Native Change Since the Previous Sample

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::sync::Arc;

// Third Party Imports

// Local Imports
use crate::Host;
use crate::domain::telemetry::{NetworkAddressChange, NetworkChange, NetworkInternet, NetworkPrimary, Probe};
use crate::domain::{readings, telemetry};
use crate::settings;
use crate::streams;
use dokime::operations::Context;
use dokime::plugin::{Observer, ObserverType, Schedule, Streams};
use dokime::{Result, Row};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Traffic per Sample and One Row per Native Change Since the Previous Sample.
struct NetworkObserver {
    host: Arc<Host>,
    started: bool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl NetworkObserver {
    fn new(host: &Arc<Host>) -> Self {
        Self { host: host.clone(), started: false }
    }
}

impl Schedule for NetworkObserver {
    const INTERVAL_SETTING: &'static str = settings::NETWORK_INTERVAL;

    async fn close(&mut self) -> Result<()> {
        self.host.network.stop();
        Ok(())
    }
}

impl Observer for NetworkObserver {
    type Streams =
        (Probe, Option<telemetry::Network>, Option<NetworkPrimary>, Option<NetworkInternet>, Vec<NetworkChange>, Vec<NetworkAddressChange>);

    fn streams() -> <Self::Streams as Streams>::Names {
        let mut names = Self::Streams::names();
        names.0 = Probe::named("Host Network Probe", "network_probe");
        names
    }

    async fn sample(&mut self, ctx: &Context) -> Result<Self::Streams> {
        if !self.started {
            self.host.network.start()?;
            self.started = true;
        }
        Ok(rows(self.host.network.collect(ctx).await?))
    }
}

/* === Public Functions === */

/// The Network Observer and Every Stream It Feeds; Native Changes Are Watched While It Samples.
pub fn catalog(host: &Arc<Host>) -> Vec<ObserverType> {
    vec![ObserverType::named(NetworkObserver::streams(), {
        let host = host.clone();
        move || NetworkObserver::new(&host)
    })]
}

/* === Private Functions === */

/// Each Group of a Reading Whose Fields Were All Read, One Row per Change; the Outcome Row Always.
fn rows(reading: readings::Network) -> <NetworkObserver as Observer>::Streams {
    let traffic = || {
        Some(telemetry::Network {
            network_interface_count: reading.network_interface_count?,
            network_recv_mb_per_second: reading.network_recv_mb_per_second?,
            network_sent_mb_per_second: reading.network_sent_mb_per_second?,
            network_total_recv_bytes: reading.network_total_recv_bytes?,
            network_total_sent_bytes: reading.network_total_sent_bytes?,
            network_rx_errors: reading.network_rx_errors?,
            network_tx_errors: reading.network_tx_errors?,
        })
    };
    let primary = || {
        Some(NetworkPrimary {
            primary_interface: reading.primary_interface?,
        })
    };
    let internet = || Some(NetworkInternet { internet: reading.internet? });
    let (mut changes, mut addresses) = (Vec::new(), Vec::new());
    for change in reading.changes {
        let (kind, adapter_id) = (change.kind, change.adapter_id);
        match change.address {
            Some(address) => addresses.push(NetworkAddressChange { change: kind, adapter_id, address }),
            None => changes.push(NetworkChange { change: kind, adapter_id }),
        }
    }
    (streams::outcome(reading.probe_status, reading.probe_error), traffic(), primary(), internet(), changes, addresses)
}

/* === Tests === */
