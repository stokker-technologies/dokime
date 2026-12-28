/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Native Radio, Adapter and Energy Mode Reads and Writes

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeSet;
use std::io;
use std::net::IpAddr;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

// Third Party Imports
use system_configuration::network_configuration::SCNetworkInterfaceType;

// Local Imports
use crate::adapters::Adapter;
use crate::controls::Timing;
use crate::domain::controls::{ControlState, Radio, RadioState};
use crate::platform::command::{bounded_output, command};
use crate::platform::macos::{adapters, bluetooth, power, wifi};
use dokime::{Error, Result};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Whether the Process Runs as Root.
pub fn administrator() -> Result<bool> {
    // SAFETY: geteuid Has No Preconditions.
    Ok(unsafe { libc::geteuid() } == 0)
}

/// Every Radio of One Kind With Whether It Is On; No Mac Has a Cellular Radio.
pub fn read_radio(kind: Radio, timing: &Timing) -> Result<ControlState> {
    let states = match kind {
        Radio::Wifi => wifi::powered(),
        Radio::Bluetooth => {
            let controllers = bluetooth::controllers(timing.control_probe).map_err(probe)?;
            controllers.into_iter().map(|controller| (controller.address, controller.on)).collect()
        }
        Radio::Cellular => Vec::new(),
    };
    let radios = states.into_iter().map(|(id, on)| RadioState { id, kind: kind.as_str().into(), on }).collect();
    Ok(ControlState { radios, ..Default::default() })
}

/// Whether the Interface Is Administratively Up.
pub fn read_adapter(id: &str) -> Result<bool> {
    let (_, request) = interface(id)?;
    Ok(flags(&request) & libc::IFF_UP as i16 != 0)
}

/// Write Each Radio, Adapter and Energy Mode of the State, Then Verify Every Target; Restoring Writes Even Targets That Already Read as
/// Requested.
pub fn apply(state: &ControlState, restoring: bool, timing: &Timing) -> Result<()> {
    for radio in &state.radios {
        let kind = radio.radio()?;
        let current = read_radio(kind, timing)?;
        let current = current
            .radios
            .iter()
            .find(|current| current.id == radio.id)
            .ok_or_else(|| Error::Invalid("Set Radio: Reconnect the Radio; It Is No Longer Present".into()))?;
        if current.on == radio.on {
            continue;
        }
        if kind != Radio::Wifi {
            return Err(Error::Invalid("Set Radio: Switch Bluetooth in Control Center; macOS Lets No Program Do It".into()));
        }
        wifi::set_power(&radio.id, radio.on).map_err(probe)?;
    }
    for adapter in &state.adapters {
        let (socket, mut request) = interface(&adapter.id)?;
        let flags = flags(&request);
        if (flags & libc::IFF_UP as i16 != 0) == adapter.enabled && !restoring {
            continue;
        }
        request.ifr_ifru.ifru_flags = if adapter.enabled { flags | libc::IFF_UP as i16 } else { flags & !(libc::IFF_UP as i16) };
        // SAFETY: The Request Names a Valid Interface Buffer for the Socket.
        if unsafe { libc::ioctl(socket.as_raw_fd(), libc::SIOCSIFFLAGS, &request) } != 0 {
            return Err(native_error());
        }
    }
    if let Some(plan) = &state.power_plan
        && (power::active_plan()?.0 != *plan || restoring)
    {
        power::set_plan(plan)?;
    }

    // Verify Every Target
    for radio in &state.radios {
        let current = read_radio(radio.radio()?, timing)?;
        if !current.radios.iter().any(|current| current.id == radio.id && current.on == radio.on) {
            return Err(Error::Invalid("Set Radio: Check System Settings; the Radio Did Not Reach the Requested State".into()));
        }
    }
    for adapter in &state.adapters {
        if read_adapter(&adapter.id)? != adapter.enabled {
            return Err(Error::Invalid("Set Adapter: Run as Root; the Adapter Did Not Reach the Requested State".into()));
        }
    }
    if let Some(plan) = &state.power_plan
        && power::active_plan()?.0 != *plan
    {
        return Err(Error::Invalid("Set Power Plan: Check System Settings; the Energy Mode Did Not Become Active".into()));
    }
    Ok(())
}

/// Whether the Adapter Is Carried Over Bluetooth.
pub fn bluetooth_adapter(adapter: &Adapter) -> Result<bool> {
    let interfaces = adapters::interfaces();
    let kind = interfaces.get(&adapter.id).and_then(|interface| interface.kind.as_ref());
    Ok(matches!(kind, Some(SCNetworkInterfaceType::Bluetooth)))
}

/// The Local Addresses of the Process's Established Non-Loopback TCP Connections.
pub fn connected_addresses(pid: u32, timing: &Timing) -> Result<BTreeSet<String>> {
    let mut command = command("/usr/sbin/lsof");
    command.args(["-a", "-p", &pid.to_string(), "-iTCP", "-sTCP:ESTABLISHED", "-n", "-P", "-Fn"]);
    let output = bounded_output(command, timing.control_probe).map_err(probe)?;
    // lsof Also Exits 1 When the Process Has No Such Connection, but Then Says Nothing.
    if !output.status.success() && !output.stderr.is_empty() {
        return Err(probe(String::from_utf8_lossy(&output.stderr).trim()));
    }
    local_addresses(&String::from_utf8_lossy(&output.stdout))
}

/* === Private Functions === */

/// A Datagram Socket and the Interface's Request Holding Its Current Flags.
fn interface(id: &str) -> Result<(OwnedFd, libc::ifreq)> {
    if id.is_empty() || id.len() >= libc::IFNAMSIZ || id.as_bytes().contains(&0) {
        return Err(Error::Invalid(format!("Set Adapter: Choose an Identity From host.network.adapters Instead of {id:?}")));
    }
    // SAFETY: socket Has No Preconditions; the Descriptor Is Owned Below.
    let descriptor = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0) };
    if descriptor < 0 {
        return Err(native_error());
    }
    // SAFETY: The Descriptor Is Valid and Owned by Nothing Else, and an All-Zero Request Is Valid.
    let (socket, mut request) = unsafe { (OwnedFd::from_raw_fd(descriptor), std::mem::zeroed::<libc::ifreq>()) };
    for (target, source) in request.ifr_name.iter_mut().zip(id.bytes()) {
        *target = source as libc::c_char;
    }
    // SAFETY: The Request Names a Valid Interface Buffer for the Socket.
    if unsafe { libc::ioctl(socket.as_raw_fd(), libc::SIOCGIFFLAGS, &mut request) } != 0 {
        return Err(native_error());
    }
    Ok((socket, request))
}

fn flags(request: &libc::ifreq) -> i16 {
    // SAFETY: SIOCGIFFLAGS Filled the Flags of This Request.
    unsafe { request.ifr_ifru.ifru_flags }
}

/// The Local Ends of lsof's `nLOCAL:PORT->REMOTE:PORT` Fields Whose Remote End Is Another Machine.
fn local_addresses(fields: &str) -> Result<BTreeSet<String>> {
    let mut locals = BTreeSet::new();
    for connection in fields.lines().filter_map(|line| line.strip_prefix('n')) {
        let Some((local, remote)) = connection.split_once("->") else {
            continue;
        };
        if !endpoint(remote)?.is_loopback() {
            locals.insert(endpoint(local)?.to_string());
        }
    }
    Ok(locals)
}

fn endpoint(text: &str) -> Result<IpAddr> {
    let address = text.rsplit_once(':').map_or(text, |(address, _)| address).trim_matches(['[', ']']);
    let address = address.split('%').next().unwrap_or_default();
    address.parse::<IpAddr>().map(|address| address.to_canonical()).map_err(|_| probe(format!("Invalid Socket Address {text}")))
}

fn native_error() -> Error {
    probe(io::Error::last_os_error())
}

fn probe(error: impl std::fmt::Display) -> Error {
    Error::Invalid(format!("Set Control: Retry Once the System Answers: {error}"))
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_addresses_skip_loopback_connections() {
        let fields = "p42\nf10\nn192.0.2.4:50123->198.51.100.7:443\nf11\nn127.0.0.1:50124->127.0.0.1:8080\nf12\nn[2001:db8::4]:50125->[2001:db8::7]:443\n";
        assert_eq!(local_addresses(fields).unwrap(), BTreeSet::from(["192.0.2.4".to_owned(), "2001:db8::4".to_owned()]));
        assert!(local_addresses("nhost:1->other:2").is_err());
    }

    #[test]
    fn the_loopback_interface_reads_as_up() {
        assert!(read_adapter("lo0").unwrap());
        assert!(read_adapter("absent0").is_err());
    }
}
