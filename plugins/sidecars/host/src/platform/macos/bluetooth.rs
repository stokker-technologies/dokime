/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Bluetooth Controller and Devices Through system_profiler, Which Needs No Bluetooth Permission

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::time::Duration;

// Third Party Imports
use serde_json::{Map, Value};

// Local Imports
use crate::collectors::bluetooth::{LinkOptions, Radio};
use crate::domain::readings::Bluetooth;
use crate::domain::telemetry::BluetoothRssi;
use crate::platform::command::{bounded_output, command};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The Link Collection's Native State: the Signal Strengths Its Last Radio Read Also Reported.
#[derive(Default)]
pub struct Link {
    heard: Vec<BluetoothRssi>,
}

/// The Bluetooth Controller, Its Paired Devices and the Signal Strength of the Connected Ones.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Controller {
    pub address: String,
    pub chipset: Option<String>,
    pub on: bool,
    pub devices: Vec<Device>,
}

/// One Paired Device.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub name: String,
    pub connected: bool,
    pub rssi_dbm: Option<f64>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Link {
    /// The Controller and Its Connected Devices; macOS Publishes No Byte Counters.
    pub fn radios(&mut self, options: &LinkOptions) -> Result<Vec<Radio>, String> {
        self.heard.clear();
        let controllers = controllers(options.probe_timeout)?;
        let connected = |controller: &Controller| controller.devices.iter().filter(|device| device.connected).count();
        let heard = controllers.iter().flat_map(|controller| &controller.devices).filter_map(|device| {
            Some(BluetoothRssi {
                bluetooth_device_name: device.name.clone(),
                bluetooth_rssi_dbm: device.rssi_dbm.filter(|_| device.connected)?,
            })
        });
        self.heard = heard.collect();
        Ok(controllers
            .iter()
            .map(|controller| Radio {
                names: controller.names().map(str::to_owned).collect(),
                connections: Some(count(connected(controller))),
                uncounted: true,
                ..Radio::default()
            })
            .collect())
    }

    /// The Connected Devices' Signal Strengths From the Same Read; Every Device When None Is Selected.
    pub fn heard(&mut self, devices: &[String]) -> Result<Vec<BluetoothRssi>, String> {
        let selected = |name: &str| {
            let name = name.to_lowercase();
            devices.is_empty() || devices.iter().any(|device| name.contains(&device.to_lowercase()))
        };
        Ok(std::mem::take(&mut self.heard).into_iter().filter(|row| selected(&row.bluetooth_device_name)).collect())
    }
}

impl Controller {
    /// The Controller's Chipset, Then Its Address.
    fn names(&self) -> impl Iterator<Item = &str> {
        self.chipset.as_deref().into_iter().chain([self.address.as_str()])
    }
}

/* === Public Functions === */

/// The Inventory Columns: the Controller Matching the Configured Adapter and Its Paired Devices.
pub fn snapshot(adapter: Option<&str>, timeout: Duration) -> Result<Bluetooth, String> {
    Ok(inventory(controllers(timeout)?, adapter))
}

/// Every Bluetooth Controller system_profiler Lists; a Mac Has One or None.
pub fn controllers(timeout: Duration) -> Result<Vec<Controller>, String> {
    let mut command = command("/usr/sbin/system_profiler");
    command.args(["-json", "SPBluetoothDataType"]);
    let output = bounded_output(command, timeout).map_err(|error| format!("Run system_profiler: {error}"))?;
    if !output.status.success() {
        return Err(format!("Run system_profiler: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    parse(&output.stdout)
}

/* === Private Functions === */

fn inventory(controllers: Vec<Controller>, filter: Option<&str>) -> Bluetooth {
    let filter = filter.map(str::trim).filter(|filter| !filter.is_empty());
    let selected = controllers
        .iter()
        .filter(|controller| filter.is_none_or(|filter| controller.names().any(|name| name.eq_ignore_ascii_case(filter))))
        .collect::<Vec<_>>();
    let mut names = selected.iter().flat_map(|controller| &controller.devices).map(|device| device.name.clone()).collect::<Vec<_>>();
    names.sort();
    let radio_state = if selected.iter().any(|controller| controller.on) {
        "on"
    } else if selected.is_empty() {
        "unavailable"
    } else {
        "off"
    };
    Bluetooth {
        bluetooth_adapter: selected.first().and_then(|controller| controller.names().next()).map(str::to_owned),
        bluetooth_adapter_count: Some(count(selected.len())),
        bluetooth_present_device_count: Some(count(names.len())),
        bluetooth_radio_state: Some(radio_state.into()),
        bluetooth_device_names: names,
        ..Bluetooth::default()
    }
}

fn parse(json: &[u8]) -> Result<Vec<Controller>, String> {
    let report = serde_json::from_slice::<Value>(json).map_err(|error| format!("Read system_profiler Output: {error}"))?;
    let sections = report["SPBluetoothDataType"].as_array().ok_or("Read system_profiler Output: No Bluetooth Section")?;
    let controller = |section: &Value| {
        let properties = section.get("controller_properties")?;
        let devices = [("device_connected", true), ("device_not_connected", false)]
            .into_iter()
            .flat_map(|(key, connected)| devices(section.get(key), connected))
            .collect();
        Some(Controller {
            address: properties["controller_address"].as_str()?.to_owned(),
            chipset: properties["controller_chipset"].as_str().map(str::to_owned),
            on: properties["controller_state"] == "attrib_on",
            devices,
        })
    };
    Ok(sections.iter().filter_map(controller).collect())
}

/// Each Device Is an Object of Its Own, With the Device Name as Its Only Key.
fn devices(list: Option<&Value>, connected: bool) -> Vec<Device> {
    let entries = list.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object).flat_map(Map::iter);
    entries
        .map(|(name, properties)| Device {
            name: name.clone(),
            connected,
            rssi_dbm: properties["device_rssi"].as_str().and_then(|rssi| rssi.split_whitespace().next()?.parse().ok()),
        })
        .collect()
}

fn count(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &[u8] = br#"{"SPBluetoothDataType": [{
        "controller_properties": {
            "controller_address": "A0:B1:C2:D3:E4:F5", "controller_chipset": "BCM_4388C2", "controller_state": "attrib_on"
        },
        "device_connected": [{"Headset": {"device_address": "00:11:22:33:44:55", "device_rssi": "-47"}}],
        "device_not_connected": [{"Mouse": {"device_address": "00:11:22:33:44:66"}}]
    }]}"#;

    #[test]
    fn the_controller_lists_its_devices_and_their_signal() {
        let controllers = parse(REPORT).unwrap();
        assert_eq!(controllers.len(), 1);
        assert_eq!(
            controllers[0].devices,
            [
                Device {
                    name: "Headset".into(),
                    connected: true,
                    rssi_dbm: Some(-47.0)
                },
                Device {
                    name: "Mouse".into(),
                    connected: false,
                    rssi_dbm: None
                },
            ]
        );
        let row = inventory(controllers.clone(), None);
        assert_eq!(row.bluetooth_adapter.as_deref(), Some("BCM_4388C2"));
        assert_eq!((row.bluetooth_adapter_count, row.bluetooth_present_device_count), (Some(1), Some(2)));
        assert_eq!(row.bluetooth_radio_state.as_deref(), Some("on"));
        assert_eq!(inventory(controllers, Some("a0:b1:c2:d3:e4:f5")).bluetooth_adapter_count, Some(1));
    }

    #[test]
    fn a_mac_without_bluetooth_reports_none() {
        let row = inventory(parse(br#"{"SPBluetoothDataType": []}"#).unwrap(), None);
        assert_eq!(row.bluetooth_adapter_count, Some(0));
        assert_eq!(row.bluetooth_radio_state.as_deref(), Some("unavailable"));
        assert!(parse(b"{}").is_err());
    }
}
