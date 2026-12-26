/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Host Bluetooth Observers: the Link Read Fresh per Sample and the Inventory, One Row per Present Device

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{sync::Arc, time::Duration};

// Third Party Imports

// Local Imports
use crate::Host;
use crate::collectors::bluetooth::{InventoryOptions, LinkOptions};
use crate::controls::Timing;
use crate::domain::telemetry::{
    Bluetooth, BluetoothConnections, BluetoothDevice, BluetoothRadios, BluetoothRssi, BluetoothThroughput, Probe,
};
use crate::settings;
use crate::streams;
use dokime::operations::Context;
use dokime::plugin::{Observer, ObserverType, Schedule, Streams};
use dokime::{Result, Row};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The Link, Read Fresh per Sample.
struct LinkObserver {
    host: Arc<Host>,
    started: bool,
}

/// The Inventory, One Row per Present Device.
struct InventoryObserver {
    host: Arc<Host>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl LinkObserver {
    fn new(host: &Arc<Host>) -> Self {
        Self { host: host.clone(), started: false }
    }
}

impl Schedule for LinkObserver {
    const INTERVAL_SETTING: &'static str = settings::BLUETOOTH_LINK_INTERVAL;

    async fn close(&mut self) -> Result<()> {
        self.host.bluetooth.stop_link();
        Ok(())
    }
}

impl Observer for LinkObserver {
    type Streams = (Probe, Option<BluetoothConnections>, Option<BluetoothThroughput>, Vec<BluetoothRssi>);

    fn streams() -> <Self::Streams as Streams>::Names {
        let mut names = Self::Streams::names();
        names.0 = Probe::named("Host Bluetooth Link Probe", "bluetooth_link_probe");
        names
    }

    async fn sample(&mut self, ctx: &Context) -> Result<Self::Streams> {
        if !self.started {
            self.host.bluetooth.start_link()?;
            self.started = true;
        }
        let options = LinkOptions {
            adapter: settings::selected(ctx, settings::BLUETOOTH_ADAPTER).await?,
            rssi_devices: settings::selections(ctx, settings::BLUETOOTH_RSSI_DEVICES).await?,
            probe_timeout: ctx.setting::<Duration>(settings::BLUETOOTH_PROBE_TIMEOUT).await?,
            minimum_rate_window: ctx.setting::<Duration>(settings::MINIMUM_RATE_WINDOW).await?,
        };
        let reading = self.host.bluetooth.link(options).await?;
        let connections = || {
            Some(BluetoothConnections {
                bluetooth_connected_device_count: reading.bluetooth_connected_device_count?,
            })
        };
        let throughput = || {
            Some(BluetoothThroughput {
                bluetooth_rx_mbps: reading.bluetooth_rx_mbps?,
                bluetooth_tx_mbps: reading.bluetooth_tx_mbps?,
            })
        };
        let outcome = streams::outcome(reading.probe_status, reading.probe_error);
        Ok((outcome, connections(), throughput(), reading.bluetooth_rssi))
    }
}

impl InventoryObserver {
    fn new(host: &Arc<Host>) -> Self {
        Self { host: host.clone() }
    }
}

impl Schedule for InventoryObserver {
    const INTERVAL_SETTING: &'static str = settings::BLUETOOTH_INTERVAL;

    async fn close(&mut self) -> Result<()> {
        self.host.bluetooth.stop_inventory();
        Ok(())
    }
}

impl Observer for InventoryObserver {
    type Streams = (Probe, Option<Bluetooth>, Option<BluetoothRadios>, Vec<BluetoothDevice>);

    fn streams() -> <Self::Streams as Streams>::Names {
        let mut names = Self::Streams::names();
        names.0 = Probe::named("Host Bluetooth Probe", "bluetooth_probe");
        names
    }

    async fn sample(&mut self, ctx: &Context) -> Result<Self::Streams> {
        let options = InventoryOptions {
            adapter: settings::selected(ctx, settings::BLUETOOTH_ADAPTER).await?,
            probe_timeout: ctx.setting::<Duration>(settings::BLUETOOTH_PROBE_TIMEOUT).await?,
            deep_refresh_interval: ctx.setting::<Duration>(settings::BLUETOOTH_DEEP_REFRESH_INTERVAL).await?,
            timing: Timing::read(ctx).await?,
        };
        let reading = self.host.bluetooth.inventory(options).await?;
        let presence = || {
            Some(Bluetooth {
                bluetooth_present_device_count: reading.bluetooth_present_device_count?,
                bluetooth_radio_state: reading.bluetooth_radio_state?,
            })
        };
        let radios = || {
            Some(BluetoothRadios {
                bluetooth_adapter_count: reading.bluetooth_adapter_count?,
            })
        };
        let device = |bluetooth_device_name| BluetoothDevice { bluetooth_device_name };
        let devices = reading.bluetooth_device_names.into_iter().map(device).collect();
        Ok((streams::outcome(reading.probe_status, reading.probe_error), presence(), radios(), devices))
    }
}

/* === Public Functions === */

/// The Link and Inventory Observers and Every Stream They Feed.
pub fn catalog(host: &Arc<Host>) -> Vec<ObserverType> {
    vec![
        ObserverType::named(LinkObserver::streams(), {
            let host = host.clone();
            move || LinkObserver::new(&host)
        }),
        ObserverType::named(InventoryObserver::streams(), {
            let host = host.clone();
            move || InventoryObserver::new(&host)
        }),
    ]
}

/* === Private Functions === */

/* === Tests === */
