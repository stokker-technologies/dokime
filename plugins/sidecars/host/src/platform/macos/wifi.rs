/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Wi-Fi Link, Scan and Power Through CoreWLAN

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use objc2::rc::{Retained, autoreleasepool};
use objc2_core_wlan::{CWChannel, CWChannelBand, CWChannelWidth, CWInterface, CWNetwork, CWSecurity, CWWiFiClient};

// Local Imports
use crate::collectors::wifi::{LatencyOptions, LinkOptions, ScanOptions, ScanReport, band};
use crate::domain::readings::WifiLink;
use crate::platform::{ScannedNetwork, WifiBand, WifiCapabilities, echo};

/* === Constants === */

/// Strongest First, so a Transition Network Reads as the Best Security It Offers.
const SECURITIES: [(CWSecurity, &str); 14] = [
    (CWSecurity::WPA3Enterprise, "WPA3-Enterprise"),
    (CWSecurity::WPA3Personal, "WPA3-Personal"),
    (CWSecurity::WPA3Transition, "WPA2/WPA3-Personal"),
    (CWSecurity::WPA2Enterprise, "WPA2-Enterprise"),
    (CWSecurity::WPA2Personal, "WPA2-Personal"),
    (CWSecurity::WPAEnterpriseMixed, "WPA/WPA2-Enterprise"),
    (CWSecurity::WPAPersonalMixed, "WPA/WPA2-Personal"),
    (CWSecurity::WPAEnterprise, "WPA-Enterprise"),
    (CWSecurity::WPAPersonal, "WPA-Personal"),
    (CWSecurity::OWETransition, "Open/OWE"),
    (CWSecurity::OWE, "OWE"),
    (CWSecurity::DynamicWEP, "Dynamic WEP"),
    (CWSecurity::WEP, "WEP"),
    (CWSecurity::None, "Open"),
];

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// The Connection of the Configured Interface; macOS Names the Network Only to Programs With Location Services Permission.
pub fn read_link(options: &LinkOptions, row: &mut WifiLink) -> Option<String> {
    autoreleasepool(|_| {
        let interfaces = interfaces(options.adapter.as_deref());
        let Some((name, interface)) = interfaces.iter().max_by_key(|(_, interface)| rssi(interface).is_some()) else {
            row.probe_status = Some("unavailable".into());
            row.associated = Some(false);
            return None;
        };
        let signal = rssi(interface);
        row.probe_status = Some("ok".into());
        row.wifi_adapter = Some(name.clone());
        row.wifi_state = Some(if signal.is_some() { "connected" } else { "disconnected" }.into());
        row.associated = Some(signal.is_some());
        let signal = signal?;
        row.wifi_rssi_dbm = Some(signal);
        row.wifi_signal_percent = Some(quality(signal));
        // SAFETY: CoreWLAN's Getters Have No Preconditions and Answer on Any Thread.
        let (ssid, bssid, security, rate, channel) =
            unsafe { (interface.ssid(), interface.bssid(), interface.security(), interface.transmitRate(), interface.wlanChannel()) };
        row.wifi_ssid = ssid.map(|name| name.to_string());
        row.wifi_bssid = bssid.map(|address| address.to_string());
        row.wifi_auth = SECURITIES.iter().find(|(known, _)| *known == security).map(|(_, name)| (*name).to_owned());
        row.wifi_tx_phy_mbps = (rate > 0.0).then_some(rate);
        let channel = channel.and_then(|channel| number(&channel));
        row.wifi_channel = channel.map(i64::from);
        row.wifi_band = channel.and_then(band);
        Some(name.clone())
    })
}

pub fn scan(options: &ScanOptions, active: bool) -> Result<ScanReport, String> {
    autoreleasepool(|_| {
        let interfaces = interfaces(options.adapter.as_deref());
        if interfaces.is_empty() {
            return Err("Scan Wi-Fi: No Wi-Fi Interface Is Present".into());
        }
        let mut report = ScanReport {
            active,
            capabilities: Some(WifiCapabilities::default()),
            ..ScanReport::default()
        };
        for (name, interface) in interfaces {
            if active {
                // SAFETY: No Name Asks for Every Network; the Call Blocks This Worker Until the Scan Ends.
                if let Err(error) = unsafe { interface.scanForNetworksWithName_error(None) } {
                    report.active = false;
                    report.error = Some(format!("Scan Wi-Fi: {}", error.localizedDescription()));
                }
            }
            // SAFETY: CoreWLAN's Getters Have No Preconditions and Answer on Any Thread.
            let (found, supported, joined) =
                unsafe { (interface.cachedScanResults(), interface.supportedWLANChannels(), interface.wlanChannel()) };
            let mut networks =
                found.iter().flat_map(|networks| networks.to_vec()).map(|network| scanned(&name, &network)).collect::<Vec<_>>();
            if let (Some(channel), Some(signal)) = (joined.and_then(|channel| number(&channel)), rssi(&interface)) {
                associate(&mut networks, channel, signal);
            }
            report.networks.extend(networks);
            let capabilities = report.capabilities.get_or_insert_default();
            for channel in supported.iter().flat_map(|channels| channels.to_vec()).filter_map(|channel| number(&channel)) {
                let band = match channel {
                    1..=14 => WifiBand::Ghz24,
                    1_001.. => WifiBand::Ghz6,
                    _ => WifiBand::Ghz5,
                };
                if !capabilities.bands.contains(&band) {
                    capabilities.bands.push(band);
                }
                capabilities.channel_14_allowed |= channel == 14;
            }
        }
        Ok(report)
    })
}

pub fn round_trip_ms(options: &LatencyOptions) -> Result<Option<f64>, String> {
    echo::round_trip_ms(&options.host, options.reply_timeout, options.payload_bytes, options.process_timeout)
}

/// Every Wi-Fi Interface and Whether Its Radio Is On.
pub fn powered() -> Vec<(String, bool)> {
    // SAFETY: CoreWLAN's Getters Have No Preconditions and Answer on Any Thread.
    autoreleasepool(|_| interfaces(None).into_iter().map(|(name, interface)| (name, unsafe { interface.powerOn() })).collect())
}

pub fn set_power(name: &str, on: bool) -> Result<(), String> {
    autoreleasepool(|_| {
        let (_, interface) = interfaces(Some(name)).pop().ok_or("The Wi-Fi Interface Is No Longer Present")?;
        // SAFETY: Setting the Power Has No Preconditions.
        unsafe { interface.setPower_error(on) }.map_err(|error| error.localizedDescription().to_string())
    })
}

/* === Private Functions === */

/// The Wi-Fi Interfaces Named as the Configured Adapter, Ignoring Case; Every One When None Is Configured.
fn interfaces(filter: Option<&str>) -> Vec<(String, Retained<CWInterface>)> {
    let filter = filter.map(str::trim).filter(|filter| !filter.is_empty());
    // SAFETY: The Shared Client Lives as Long as the Process and Answers on Any Thread.
    let interfaces = unsafe { CWWiFiClient::sharedWiFiClient().interfaces() };
    let named = |interface: Retained<CWInterface>| Some((unsafe { interface.interfaceName() }?.to_string(), interface));
    let interfaces = interfaces.iter().flat_map(|interfaces| interfaces.to_vec()).filter_map(named);
    interfaces.filter(|(name, _)| filter.is_none_or(|filter| name.eq_ignore_ascii_case(filter))).collect()
}

/// The Received Signal; CoreWLAN Reports Zero Without a Connection.
fn rssi(interface: &CWInterface) -> Option<f64> {
    // SAFETY: CoreWLAN's Getters Have No Preconditions and Answer on Any Thread.
    let rssi = unsafe { interface.rssiValue() };
    (rssi != 0).then_some(rssi as f64)
}

/// Signal Quality as Windows Scales It: -100 dBm Is 0 % and -50 dBm Is 100 %.
fn quality(rssi_dbm: f64) -> f64 {
    ((rssi_dbm + 100.0) * 2.0).clamp(0.0, 100.0)
}

/// The Channel Number, With 6 GHz Channels Encoded as 1000 Plus Their Display Channel.
fn number(channel: &CWChannel) -> Option<u32> {
    // SAFETY: CoreWLAN's Getters Have No Preconditions and Answer on Any Thread.
    let (number, band) = unsafe { (channel.channelNumber(), channel.channelBand()) };
    let number = u32::try_from(number).ok().filter(|number| *number != 0)?;
    Some(if band == CWChannelBand::Band6GHz { 1_000 + number } else { number })
}

fn scanned(adapter: &str, network: &CWNetwork) -> ScannedNetwork {
    // SAFETY: CoreWLAN's Getters Have No Preconditions and Answer on Any Thread.
    let (ssid, bssid, signal, channel) = unsafe { (network.ssid(), network.bssid(), network.rssiValue() as f64, network.wlanChannel()) };
    let security = SECURITIES.iter().find(|(security, _)| unsafe { network.supportsSecurity(*security) });
    let width = channel.as_ref().and_then(|channel| match unsafe { channel.channelWidth() } {
        CWChannelWidth::Width20MHz => Some(20),
        CWChannelWidth::Width40MHz => Some(40),
        CWChannelWidth::Width80MHz => Some(80),
        CWChannelWidth::Width160MHz => Some(160),
        _ => None,
    });
    ScannedNetwork {
        adapter: Some(adapter.into()),
        ssid: ssid.map(|name| name.to_string()),
        bssid: bssid.map(|address| address.to_string()),
        signal_percent: Some(quality(signal)),
        rssi_dbm: Some(signal),
        channel: channel.and_then(|channel| number(&channel)),
        channel_width_mhz: width,
        center_channel: None,
        security: security.map(|(_, name)| (*name).to_owned()),
        associated: false,
    }
}

/// Mark the Joined Network; Without Location Permission No Network Has an Address, so the Closest Signal on the Channel Names It.
fn associate(networks: &mut [ScannedNetwork], channel: u32, signal: f64) {
    let distance = |network: &ScannedNetwork| network.rssi_dbm.map_or(f64::INFINITY, |rssi| (rssi - signal).abs());
    let joined = networks
        .iter_mut()
        .filter(|network| network.channel == Some(channel))
        .min_by(|left, right| distance(left).total_cmp(&distance(right)));
    if let Some(network) = joined {
        network.associated = true;
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_closest_signal_on_the_joined_channel_is_the_joined_network() {
        let network = |channel, rssi| ScannedNetwork {
            channel: Some(channel),
            rssi_dbm: Some(rssi),
            ..ScannedNetwork::default()
        };
        let mut networks = [network(36, -80.0), network(36, -52.0), network(6, -50.0)];
        associate(&mut networks, 36, -50.0);
        assert_eq!(networks.map(|network| network.associated), [false, true, false]);
        assert_eq!((quality(-100.0), quality(-60.0), quality(-30.0)), (0.0, 80.0, 100.0));
    }

    #[test]
    fn reading_the_interfaces_needs_no_permission() {
        for (name, _) in powered() {
            assert!(!name.is_empty());
        }
    }
}
