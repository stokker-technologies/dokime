/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Host Wi-Fi Observers: the Link, the Scan and the Latency Probe, Each One Native Measurement per Sample

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{sync::Arc, time::Duration};

// Third Party Imports

// Local Imports
use crate::Host;
use crate::collectors::wifi::{LatencyOptions, LinkOptions, ScanOptions, ScanReadings};
use crate::domain::telemetry::{
    Probe, WifiAdapter, WifiChannels, WifiCipher, WifiCongestion, WifiLatency, WifiLink, WifiLoss, WifiNetwork, WifiNetworkName,
    WifiNetworkRssi, WifiPhyRate, WifiProfile, WifiRssi, WifiSecurity, WifiSignal, WifiThroughput,
};
use crate::settings;
use crate::streams;
use dokime::operations::Context;
use dokime::plugin::{Observer, ObserverType, Schedule, Streams};
use dokime::{Error, Result, Row};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The Adapter and Its Association, Read Fresh per Sample.
struct LinkObserver {
    host: Arc<Host>,
    started: bool,
}

/// One Scan per Sample: Every Network Heard, Channel Occupancy and Congestion.
struct ScanObserver {
    host: Arc<Host>,
}

/// One Echo per Sample.
struct LatencyObserver {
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
    const INTERVAL_SETTING: &'static str = settings::WIFI_LINK_INTERVAL;

    async fn close(&mut self) -> Result<()> {
        self.host.wifi.stop_link();
        Ok(())
    }
}

impl Observer for LinkObserver {
    type Streams = (
        Probe,
        Option<WifiAdapter>,
        Option<WifiLink>,
        Option<WifiSecurity>,
        Option<WifiCipher>,
        Option<WifiProfile>,
        Option<WifiSignal>,
        Option<WifiRssi>,
        Option<WifiPhyRate>,
        Option<WifiThroughput>,
    );

    fn streams() -> <Self::Streams as Streams>::Names {
        let mut names = Self::Streams::names();
        names.0 = Probe::named("Host Wi-Fi Link Probe", "wifi_link_probe");
        names
    }

    async fn sample(&mut self, ctx: &Context) -> Result<Self::Streams> {
        if !self.started {
            self.host.wifi.start_link()?;
            self.started = true;
        }
        let options = LinkOptions {
            adapter: settings::selected(ctx, settings::WIFI_ADAPTER).await?,
            probe_timeout: ctx.setting::<Duration>(settings::WIFI_LINK_PROBE_TIMEOUT).await?,
            minimum_rate_window: ctx.setting::<Duration>(settings::MINIMUM_RATE_WINDOW).await?,
        };
        let reading = self.host.wifi.link(options).await?;
        let adapter = || {
            Some(WifiAdapter {
                wifi_adapter: reading.wifi_adapter?,
                wifi_state: reading.wifi_state?,
                associated: reading.associated?,
            })
        };
        let link = || {
            Some(WifiLink {
                wifi_ssid: reading.wifi_ssid?,
                wifi_bssid: reading.wifi_bssid?,
                wifi_channel: reading.wifi_channel?,
                wifi_band: reading.wifi_band?,
            })
        };
        let security = || Some(WifiSecurity { wifi_auth: reading.wifi_auth? });
        let cipher = || {
            Some(WifiCipher {
                wifi_radio: reading.wifi_radio?,
                wifi_cipher: reading.wifi_cipher?,
            })
        };
        let profile = || Some(WifiProfile { wifi_profile: reading.wifi_profile? });
        let signal = || {
            Some(WifiSignal {
                wifi_signal_percent: reading.wifi_signal_percent?,
            })
        };
        let rssi = || Some(WifiRssi { wifi_rssi_dbm: reading.wifi_rssi_dbm? });
        let phy_rate = || {
            Some(WifiPhyRate {
                wifi_rx_phy_mbps: reading.wifi_rx_phy_mbps?,
                wifi_tx_phy_mbps: reading.wifi_tx_phy_mbps?,
            })
        };
        let throughput = || {
            Some(WifiThroughput {
                wifi_rx_mbps: reading.wifi_rx_mbps?,
                wifi_tx_mbps: reading.wifi_tx_mbps?,
            })
        };
        let outcome = streams::outcome(reading.probe_status, reading.probe_error);
        Ok((outcome, adapter(), link(), security(), cipher(), profile(), signal(), rssi(), phy_rate(), throughput()))
    }
}

impl ScanObserver {
    fn new(host: &Arc<Host>) -> Self {
        Self { host: host.clone() }
    }
}

impl Schedule for ScanObserver {
    const INTERVAL_SETTING: &'static str = settings::WIFI_SCAN_INTERVAL;

    async fn close(&mut self) -> Result<()> {
        self.host.wifi.stop_scan();
        Ok(())
    }
}

impl Observer for ScanObserver {
    type Streams = (Probe, Vec<WifiNetwork>, Vec<WifiChannels>, Vec<WifiNetworkName>, Vec<WifiNetworkRssi>, WifiCongestion);

    fn streams() -> <Self::Streams as Streams>::Names {
        let mut names = Self::Streams::names();
        names.0 = Probe::named("Host Wi-Fi Scan Probe", "wifi_scan_probe");
        names
    }

    async fn sample(&mut self, ctx: &Context) -> Result<Self::Streams> {
        let options = ScanOptions {
            adapter: settings::selected(ctx, settings::WIFI_ADAPTER).await?,
            probe_timeout: ctx.setting::<Duration>(settings::WIFI_SCAN_PROBE_TIMEOUT).await?,
            window: ctx.setting::<Duration>(settings::WIFI_SCAN_WINDOW).await?,
            minimum_interval: ctx.setting::<Duration>(settings::MINIMUM_SCAN_INTERVAL).await?,
            congestion_weight: ctx.setting::<f64>(settings::CONGESTION_NETWORK_WEIGHT).await?,
        };
        Ok(scanned(self.host.wifi.scan(options).await?))
    }
}

impl LatencyObserver {
    fn new(host: &Arc<Host>) -> Self {
        Self { host: host.clone() }
    }
}

impl Schedule for LatencyObserver {
    const INTERVAL_SETTING: &'static str = settings::WIFI_LATENCY_INTERVAL;
}

impl Observer for LatencyObserver {
    type Streams = (Probe, Option<WifiLatency>, Option<WifiLoss>);

    fn streams() -> <Self::Streams as Streams>::Names {
        let mut names = Self::Streams::names();
        names.0 = Probe::named("Host Wi-Fi Latency Probe", "wifi_latency_probe");
        names
    }

    async fn sample(&mut self, ctx: &Context) -> Result<Self::Streams> {
        let host = match settings::selected(ctx, settings::LATENCY_HOST).await? {
            Some(host) => host,
            None => match settings::setting(settings::LATENCY_HOST)?.kind {
                settings::Kind::Text { default } => default.into(),
                _ => return Err(Error::Invalid("Read Setting Latency Host: Declare a Text Default".into())),
            },
        };
        let payload_bytes = ctx.setting::<i64>(settings::ECHO_PAYLOAD_BYTES).await?;
        let options = LatencyOptions {
            host,
            reply_timeout: ctx.setting::<Duration>(settings::ECHO_REPLY_TIMEOUT).await?,
            process_timeout: ctx.setting::<Duration>(settings::LATENCY_PROCESS_TIMEOUT).await?,
            payload_bytes: u32::try_from(payload_bytes)
                .map_err(|_| Error::Invalid("Read Setting Echo Payload: Configure a Size Below 4 GiB in the Plugin Settings".into()))?,
        };
        let reading = self.host.wifi.latency(options).await?;
        let latency = || {
            Some(WifiLatency {
                wifi_latency_host: reading.wifi_latency_host.clone()?,
                wifi_latency_ms: reading.wifi_latency_ms?,
            })
        };
        let loss = || {
            Some(WifiLoss {
                wifi_latency_host: reading.wifi_latency_host.clone()?,
                wifi_packet_loss_percent: reading.wifi_packet_loss_percent?,
            })
        };
        let rows = (latency(), loss());
        Ok((streams::outcome(reading.probe_status, reading.probe_error), rows.0, rows.1))
    }
}

/* === Public Functions === */

/// The Link, Scan and Latency Observers and Every Stream They Feed.
pub fn catalog(host: &Arc<Host>) -> Vec<ObserverType> {
    vec![
        ObserverType::named(LinkObserver::streams(), {
            let host = host.clone();
            move || LinkObserver::new(&host)
        }),
        ObserverType::named(ScanObserver::streams(), {
            let host = host.clone();
            move || ScanObserver::new(&host)
        }),
        ObserverType::named(LatencyObserver::streams(), {
            let host = host.clone();
            move || LatencyObserver::new(&host)
        }),
    ]
}

/* === Private Functions === */

/// One Outcome and Congestion Row per Scan, and Each Network's Available Measurements.
fn scanned(readings: ScanReadings) -> <ScanObserver as Observer>::Streams {
    let mut first = readings.networks.first().cloned().unwrap_or_default();
    let outcome = streams::outcome(first.scan_status.take(), first.scan_error.take());
    let (mut networks, mut names, mut strengths) = (Vec::new(), Vec::new(), Vec::new());
    for reading in readings.networks {
        let Some(wifi_bssid) = reading.wifi_bssid else {
            continue;
        };
        if let (Some(wifi_signal_percent), Some(wifi_channel), Some(wifi_band), Some(associated)) =
            (reading.wifi_signal_percent, reading.wifi_channel, reading.wifi_band, reading.associated)
        {
            networks.push(WifiNetwork {
                wifi_bssid: wifi_bssid.clone(),
                wifi_signal_percent,
                wifi_channel,
                wifi_band,
                associated,
            });
        }
        if let (Some(wifi_ssid), Some(wifi_security)) = (reading.wifi_ssid, reading.wifi_security) {
            names.push(WifiNetworkName {
                wifi_bssid: wifi_bssid.clone(),
                wifi_ssid,
                wifi_security,
            });
        }
        if let Some(wifi_rssi_dbm) = reading.wifi_rssi_dbm {
            strengths.push(WifiNetworkRssi { wifi_bssid, wifi_rssi_dbm });
        }
    }
    (outcome, networks, readings.channels, names, strengths, WifiCongestion::from(first))
}

/* === Tests === */
