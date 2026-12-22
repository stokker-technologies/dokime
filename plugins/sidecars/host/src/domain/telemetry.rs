/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Host Telemetry Rows With Their Labels, Units and Measurement Presence

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::domain::readings::WifiScan;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// One Collection Outcome: `ok`, or `error` With the Error Text; the Text Is Empty on Success.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host")]
pub struct Probe {
    #[dokime(label = "Outcome")]
    pub outcome: String,
    #[dokime(label = "Error")]
    pub error: String,
}

/// The Host, Operating System and Processor Identity.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host System Identity")]
pub struct SystemIdentity {
    #[dokime(label = "Host Name")]
    pub host_name: String,
    #[dokime(label = "User")]
    pub user: String,
    #[dokime(label = "OS Name")]
    pub os_name: String,
    #[dokime(label = "OS Version")]
    pub os_version: String,
    #[dokime(label = "Kernel Version")]
    pub kernel_version: String,
    #[dokime(label = "CPU Architecture")]
    pub cpu_architecture: String,
    #[dokime(label = "CPU Name")]
    pub cpu_name: String,
    #[dokime(label = "CPU Brand")]
    pub cpu_brand: String,
    #[dokime(label = "CPU Vendor")]
    pub cpu_vendor_id: String,
    #[dokime(label = "CPU Frequency", unit = "MHz")]
    pub cpu_frequency_mhz: i64,
    #[dokime(label = "Physical CPU Count")]
    pub physical_cpu_count: i64,
    #[dokime(label = "Logical CPU Count")]
    pub logical_cpu_count: i64,
}

/// The Configured Git User; Silent Until Both Name and Email Are Configured.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Git Identity")]
pub struct SystemGit {
    #[dokime(label = "Git User Name")]
    pub git_user_name: String,
    #[dokime(label = "Git User Email")]
    pub git_user_email: String,
}

/// Processor Utilization, Memory and Uptime.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", identifier = "system", label = "Host System")]
pub struct SystemResources {
    #[dokime(label = "CPU Load", unit = "%")]
    pub cpu_load_percent: f64,
    #[dokime(label = "Memory Total", unit = "B")]
    pub memory_total_bytes: i64,
    #[dokime(label = "Memory Used", unit = "B")]
    pub memory_used_bytes: i64,
    #[dokime(label = "Memory Pressure", unit = "%")]
    pub memory_pressure_percent: f64,
    #[dokime(label = "Memory Used", unit = "GiB")]
    pub memory_used_gib: f64,
    #[dokime(label = "Memory Total", unit = "GiB")]
    pub memory_total_gib: f64,
    #[dokime(label = "System Uptime", unit = "s")]
    pub system_uptime_s: f64,
    #[dokime(label = "Temperature Sensor Count")]
    pub temperature_sensor_count: i64,
}

/// The Hottest Sensor; Silent Without a Readable Sensor.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Temperature")]
pub struct SystemTemperature {
    #[dokime(label = "Max Temperature", unit = "°C")]
    pub max_temperature_c: f64,
}

/// Calibrated Capacity and the Load It Implies; Silent Until Calibrated.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host CPU Capacity")]
pub struct CpuCapacity {
    #[dokime(label = "Calibrated CPU Capacity", unit = "GFLOP/s")]
    pub cpu_capacity_gflops: f64,
    #[dokime(label = "Estimated CPU Load", unit = "GFLOP/s")]
    pub cpu_load_gflops: f64,
}

/// Battery Charge and Energy; Silent Without a Battery.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Battery")]
pub struct Battery {
    #[dokime(label = "Battery", unit = "%")]
    pub battery_percent: f64,
    #[dokime(label = "Battery State")]
    pub battery_state: String,
    #[dokime(label = "Battery Power Plugged")]
    pub battery_power_plugged: bool,
    #[dokime(label = "Battery Technology")]
    pub battery_technology: String,
    #[dokime(label = "Battery State of Charge")]
    pub battery_state_of_charge_ratio: f64,
    #[dokime(label = "Battery Energy", unit = "Wh")]
    pub battery_energy_wh: f64,
    #[dokime(label = "Battery Energy Full", unit = "Wh")]
    pub battery_energy_full_wh: f64,
    #[dokime(label = "Battery Energy Full Design", unit = "Wh")]
    pub battery_energy_full_design_wh: f64,
    #[dokime(label = "Battery Energy Rate", unit = "W")]
    pub battery_energy_rate_w: f64,
    #[dokime(label = "Battery Voltage", unit = "V")]
    pub battery_voltage_v: f64,
    #[dokime(label = "Battery State of Health")]
    pub battery_state_of_health_ratio: f64,
}

/// Battery Vendor, Model and Serial Number When the Battery Reports All Three.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Battery Identity")]
pub struct BatteryIdentity {
    #[dokime(label = "Battery Vendor")]
    pub battery_vendor: String,
    #[dokime(label = "Battery Model")]
    pub battery_model: String,
    #[dokime(label = "Battery Serial Number")]
    pub battery_serial_number: String,
}

/// Battery Temperature When the Battery Reports It.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Battery Temperature")]
pub struct BatteryTemperature {
    #[dokime(label = "Battery Temperature", unit = "°C")]
    pub battery_temperature_c: f64,
}

/// Time to Full While Charging.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Battery Time to Full")]
pub struct BatteryTimeToFull {
    #[dokime(label = "Battery Time to Full", unit = "s")]
    pub battery_time_to_full_s: f64,
}

/// Time to Empty While Discharging.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Battery Time to Empty")]
pub struct BatteryTimeToEmpty {
    #[dokime(label = "Battery Time to Empty", unit = "s")]
    pub battery_time_to_empty_s: f64,
}

/// Charge Cycles When the Battery Reports Them.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Battery Cycles")]
pub struct BatteryCycles {
    #[dokime(label = "Battery Cycle Count")]
    pub battery_cycle_count: i64,
}

/// The Active Named Power Plan and the Mode It Selects; Silent Where the Platform Has None.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Power Plan")]
pub struct PowerPlan {
    #[dokime(label = "Power Plan")]
    pub power_plan_name: String,
    #[dokime(label = "Power Plan GUID")]
    pub power_plan_guid: String,
    #[dokime(label = "Power Mode")]
    pub power_mode: String,
    #[dokime(label = "Power Mode Performance Bias")]
    pub power_mode_performance_bias: i64,
}

/// Interface Count and Traffic Across Every Interface.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Network")]
pub struct Network {
    #[dokime(label = "Network Interface Count")]
    pub network_interface_count: i64,
    #[dokime(label = "Network RX", unit = "MB/s")]
    pub network_recv_mb_per_second: f64,
    #[dokime(label = "Network TX", unit = "MB/s")]
    pub network_sent_mb_per_second: f64,
    #[dokime(label = "Network Total RX", unit = "B")]
    pub network_total_recv_bytes: i64,
    #[dokime(label = "Network Total TX", unit = "B")]
    pub network_total_sent_bytes: i64,
    #[dokime(label = "Network RX Errors")]
    pub network_rx_errors: i64,
    #[dokime(label = "Network TX Errors")]
    pub network_tx_errors: i64,
}

/// The Adapter Carrying the Default Route; Silent Without One.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Primary Interface")]
pub struct NetworkPrimary {
    #[dokime(label = "Primary Interface")]
    pub primary_interface: String,
}

/// Whether the Host Reaches the Internet; Silent When the Platform Cannot Tell.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Internet")]
pub struct NetworkInternet {
    #[dokime(label = "Internet")]
    pub internet: bool,
}

/// One Row per Link or Route Change Since the Previous Collection.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Network Change")]
pub struct NetworkChange {
    #[dokime(label = "Change")]
    pub change: String,
    #[dokime(label = "Adapter")]
    pub adapter_id: String,
}

/// One Row per Address Added or Removed Since the Previous Collection.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Address Change")]
pub struct NetworkAddressChange {
    #[dokime(label = "Change")]
    pub change: String,
    #[dokime(label = "Adapter")]
    pub adapter_id: String,
    #[dokime(label = "Address")]
    pub address: String,
}

/// The Selected Wi-Fi Adapter and Its Connection State; Silent Without an Adapter.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Wi-Fi Adapter")]
pub struct WifiAdapter {
    #[dokime(label = "Wi-Fi Adapter")]
    pub wifi_adapter: String,
    #[dokime(label = "Wi-Fi State")]
    pub wifi_state: String,
    #[dokime(label = "Associated")]
    pub associated: bool,
}

/// The Associated Network; Silent While Disconnected.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Wi-Fi Link")]
pub struct WifiLink {
    #[dokime(label = "Wi-Fi SSID")]
    pub wifi_ssid: String,
    #[dokime(label = "Wi-Fi BSSID")]
    pub wifi_bssid: String,
    #[dokime(label = "Wi-Fi Channel")]
    pub wifi_channel: i64,
    #[dokime(label = "Wi-Fi Band")]
    pub wifi_band: String,
}

/// The Authentication of the Association; Silent While Disconnected.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Wi-Fi Security")]
pub struct WifiSecurity {
    #[dokime(label = "Wi-Fi Auth")]
    pub wifi_auth: String,
}

/// The Radio Type and Cipher Where the Platform Reports Both; Silent While Disconnected.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Wi-Fi Radio and Cipher")]
pub struct WifiCipher {
    #[dokime(label = "Wi-Fi Radio")]
    pub wifi_radio: String,
    #[dokime(label = "Wi-Fi Cipher")]
    pub wifi_cipher: String,
}

/// The Profile of the Connection; Silent Without One.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Wi-Fi Profile")]
pub struct WifiProfile {
    #[dokime(label = "Wi-Fi Profile")]
    pub wifi_profile: String,
}

/// Signal Quality; Silent While Disconnected.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Wi-Fi Signal")]
pub struct WifiSignal {
    #[dokime(label = "Wi-Fi Signal", unit = "%")]
    pub wifi_signal_percent: f64,
}

/// Signal Strength Where the Driver Reports It; Silent While Disconnected.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Wi-Fi RSSI")]
pub struct WifiRssi {
    #[dokime(label = "Wi-Fi RSSI", unit = "dBm")]
    pub wifi_rssi_dbm: f64,
}

/// Negotiated Receive and Transmit Rates; Silent While Disconnected.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Wi-Fi PHY Rate")]
pub struct WifiPhyRate {
    #[dokime(label = "Wi-Fi RX PHY Rate", unit = "Mbps")]
    pub wifi_rx_phy_mbps: f64,
    #[dokime(label = "Wi-Fi TX PHY Rate", unit = "Mbps")]
    pub wifi_tx_phy_mbps: f64,
}

/// Adapter Traffic Since the Previous Collection; Silent Without Its Counters.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Wi-Fi Throughput")]
pub struct WifiThroughput {
    #[dokime(label = "Wi-Fi RX Throughput", unit = "Mbps")]
    pub wifi_rx_mbps: f64,
    #[dokime(label = "Wi-Fi TX Throughput", unit = "Mbps")]
    pub wifi_tx_mbps: f64,
}

/// One Row per Scanned Network Reporting Its BSSID, Signal and Channel; All Rows of a Scan Share Its Timestamp.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Wi-Fi Network")]
pub struct WifiNetwork {
    #[dokime(label = "Wi-Fi BSSID")]
    pub wifi_bssid: String,
    #[dokime(label = "Wi-Fi Signal", unit = "%")]
    pub wifi_signal_percent: f64,
    #[dokime(label = "Wi-Fi Channel")]
    pub wifi_channel: i64,
    #[dokime(label = "Wi-Fi Band")]
    pub wifi_band: String,
    #[dokime(label = "Associated")]
    pub associated: bool,
}

/// The SSID and Security of Each Scanned Network Broadcasting Both.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Wi-Fi Network Name")]
pub struct WifiNetworkName {
    #[dokime(label = "Wi-Fi BSSID")]
    pub wifi_bssid: String,
    #[dokime(label = "Wi-Fi SSID")]
    pub wifi_ssid: String,
    #[dokime(label = "Wi-Fi Security")]
    pub wifi_security: String,
}

/// One Channel of the Adapter's Full Band Plan With the Number of Networks Occupying It, Including Zero.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Wi-Fi Channels")]
pub struct WifiChannels {
    #[dokime(label = "Sample Index")]
    pub sample_index: i64,
    #[dokime(label = "Wi-Fi Band")]
    pub wifi_band: String,
    #[dokime(label = "Wi-Fi Channel")]
    pub wifi_channel: i64,
    #[dokime(label = "Networks on Channel")]
    pub occupancy: i64,
}

/// The Signal Strength of Each Scanned Network Where the Driver Reports It.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Wi-Fi Network RSSI")]
pub struct WifiNetworkRssi {
    #[dokime(label = "Wi-Fi BSSID")]
    pub wifi_bssid: String,
    #[dokime(label = "Wi-Fi RSSI", unit = "dBm")]
    pub wifi_rssi_dbm: f64,
}

/// One Scan's Congestion; Association and Model Inputs May Be Unavailable.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Wi-Fi Congestion")]
pub struct WifiCongestion {
    #[dokime(label = "Scan Networks")]
    pub scan_network_count: Option<i64>,
    #[dokime(label = "Active Wi-Fi Channel")]
    pub active_wifi_channel: Option<i64>,
    #[dokime(label = "Active Wi-Fi Band")]
    pub active_wifi_band: Option<String>,
    #[dokime(label = "Active Wi-Fi SSID")]
    pub active_wifi_ssid: Option<String>,
    #[dokime(label = "Wi-Fi Congestion")]
    pub wifi_network_congestion_score: Option<f64>,
    #[dokime(label = "Congestion Model")]
    pub congestion_model: Option<String>,
}

/// Echo Round Trip and Loss; Silent When the Probe Cannot Run or the Reply Is Lost.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Wi-Fi Latency")]
pub struct WifiLatency {
    #[dokime(label = "Wi-Fi Latency Host")]
    pub wifi_latency_host: String,
    #[dokime(label = "Wi-Fi Latency", unit = "ms")]
    pub wifi_latency_ms: f64,
}

/// Loss of Each Echo That Ran: 0 for a Reply, 100 for a Lost One.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Wi-Fi Packet Loss")]
pub struct WifiLoss {
    #[dokime(label = "Wi-Fi Latency Host")]
    pub wifi_latency_host: String,
    #[dokime(label = "Wi-Fi Packet Loss", unit = "%")]
    pub wifi_packet_loss_percent: f64,
}

/// Present Devices and the Radio State.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Bluetooth")]
pub struct Bluetooth {
    #[dokime(label = "Present Bluetooth Devices")]
    pub bluetooth_present_device_count: i64,
    #[dokime(label = "Bluetooth Radio State")]
    pub bluetooth_radio_state: String,
}

/// The Number of Bluetooth Radios; Silent When They Cannot Be Read.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Bluetooth Radios")]
pub struct BluetoothRadios {
    #[dokime(label = "Bluetooth Adapters")]
    pub bluetooth_adapter_count: i64,
}

/// Connected Devices; Silent Where the Platform Does Not Report Them.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Bluetooth Connections")]
pub struct BluetoothConnections {
    #[dokime(label = "Connected Bluetooth Devices")]
    pub bluetooth_connected_device_count: i64,
}

/// Radio Traffic Since the Previous Collection; Silent Without Its Counters.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Bluetooth Throughput")]
pub struct BluetoothThroughput {
    #[dokime(label = "Bluetooth RX Throughput", unit = "Mbps")]
    pub bluetooth_rx_mbps: f64,
    #[dokime(label = "Bluetooth TX Throughput", unit = "Mbps")]
    pub bluetooth_tx_mbps: f64,
}

/// One Row per Device Heard Advertising Its Name Since the Previous Collection, With Its Newest Signal Strength.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Bluetooth RSSI")]
pub struct BluetoothRssi {
    #[dokime(label = "Bluetooth Device")]
    pub bluetooth_device_name: String,
    #[dokime(label = "Bluetooth RSSI", unit = "dBm")]
    pub bluetooth_rssi_dbm: f64,
}

/// One Row per Present Device; All Rows of an Inventory Share Its Timestamp.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", label = "Host Bluetooth Device")]
pub struct BluetoothDevice {
    #[dokime(label = "Bluetooth Device")]
    pub bluetooth_device_name: String,
}

/// Measured Closed-Loop Utilization per Controller Period of a Percent Hold.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", identifier = "cpu_load_percent_control", label = "CPU Load Control")]
pub struct LoadPercentControl {
    #[dokime(label = "Target", unit = "%")]
    pub target_percent: f64,
    #[dokime(label = "Measured", unit = "%")]
    pub measured_percent: f64,
    #[dokime(label = "Duty", unit = "%")]
    pub duty_percent: f64,
    #[dokime(label = "Generator", unit = "FLOP/s")]
    pub generator_flops: f64,
}

/// Measured Closed-Loop Throughput per Controller Period of a FLOP/s Hold.
#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "host", identifier = "cpu_load_flops_control", label = "CPU Throughput Control")]
pub struct LoadFlopsControl {
    #[dokime(label = "Target", unit = "FLOP/s")]
    pub target_flops: f64,
    #[dokime(label = "Measured", unit = "FLOP/s")]
    pub measured_flops: f64,
    #[dokime(label = "Duty", unit = "%")]
    pub duty_percent: f64,
    #[dokime(label = "Generator", unit = "FLOP/s")]
    pub generator_flops: f64,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl From<WifiScan> for WifiCongestion {
    fn from(reading: WifiScan) -> Self {
        Self {
            scan_network_count: reading.scan_network_count,
            active_wifi_channel: reading.active_wifi_channel,
            active_wifi_band: reading.active_wifi_band,
            active_wifi_ssid: reading.active_wifi_ssid,
            wifi_network_congestion_score: reading.wifi_network_congestion_score,
            congestion_model: reading.congestion_model,
        }
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
