/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Native Adapter Inventory Through getifaddrs, SystemConfiguration and the Interface List

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeMap;
use std::ffi::CStr;
use std::io;
use std::mem;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::ptr::null_mut;
use std::time::Duration;

// Third Party Imports
use system_configuration::network_configuration::{SCNetworkInterfaceType, get_interfaces};

// Local Imports
use crate::adapters::{Adapter, AdapterKind, AdapterStatus, Address, Snapshot};
use crate::platform::macos::store::Store;
use dokime::{Error, Result};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// What SystemConfiguration Knows of One Interface.
pub struct Interface {
    pub kind: Option<SCNetworkInterfaceType>,
    pub label: Option<String>,
}

/// The getifaddrs List, Freed Once on Drop.
struct List(*mut libc::ifaddrs);

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Drop for List {
    fn drop(&mut self) {
        // SAFETY: The List Came From getifaddrs and Is Not Used Again.
        unsafe { libc::freeifaddrs(self.0) };
    }
}

/* === Public Functions === */

/// Every Adapter Through getifaddrs, With configd's Link, Router, DNS and DHCP State.
pub fn snapshot(_: Duration) -> Result<Snapshot> {
    let mut first = null_mut();
    // SAFETY: getifaddrs Owns the Linked List Until freeifaddrs in List::drop.
    if unsafe { libc::getifaddrs(&mut first) } != 0 {
        return Err(probe(io::Error::last_os_error()));
    }
    let _list = List(first);
    let store = Store::open().ok_or_else(|| probe("configd Did Not Answer"))?;
    let interfaces = interfaces();
    let mut adapters = BTreeMap::new();
    let mut current = first;
    while !current.is_null() {
        // SAFETY: Every Entry of the Live List Is Valid, and Its Name Is NUL-Terminated.
        let entry = unsafe { &*current };
        let name = unsafe { CStr::from_ptr(entry.ifa_name) }.to_string_lossy().into_owned();
        current = entry.ifa_next;
        let adapter = adapters.entry(name.clone()).or_insert_with(|| adapter(&name, entry.ifa_flags, &store, interfaces.get(&name)));
        if entry.ifa_addr.is_null() {
            continue;
        }
        // SAFETY: Each Address and Netmask Has the Layout Its Family Names.
        match unsafe { (*entry.ifa_addr).sa_family as i32 } {
            libc::AF_LINK => {
                let link = unsafe { &*entry.ifa_addr.cast::<libc::sockaddr_dl>() };
                if link.sdl_alen == 6 {
                    // The Hardware Address Follows the Interface Name and May Reach Past the Declared Array.
                    let data = unsafe { link.sdl_data.as_ptr().cast::<u8>().add(usize::from(link.sdl_nlen)) };
                    let bytes = unsafe { std::slice::from_raw_parts(data, 6) };
                    adapter.mac = Some(bytes.iter().map(|byte| format!("{byte:02x}")).collect::<Vec<_>>().join(":"));
                }
                if let Some((mtu, speed)) = link_data(link.sdl_index) {
                    adapter.mtu = mtu;
                    adapter.speed_bps = (speed != 0).then_some(speed);
                }
            }
            libc::AF_INET => {
                let ip = unsafe { &*entry.ifa_addr.cast::<libc::sockaddr_in>() };
                let prefix = if entry.ifa_netmask.is_null() {
                    0
                } else {
                    unsafe { (*entry.ifa_netmask.cast::<libc::sockaddr_in>()).sin_addr.s_addr }.count_ones()
                };
                adapter.ipv4.push(Address {
                    address: Ipv4Addr::from(ip.sin_addr.s_addr.to_ne_bytes()).to_string(),
                    prefix,
                    scope: None,
                });
            }
            libc::AF_INET6 => {
                let ip = unsafe { &*entry.ifa_addr.cast::<libc::sockaddr_in6>() };
                let prefix = if entry.ifa_netmask.is_null() {
                    0
                } else {
                    unsafe { (*entry.ifa_netmask.cast::<libc::sockaddr_in6>()).sin6_addr.s6_addr }
                        .iter()
                        .map(|byte| byte.count_ones())
                        .sum()
                };
                adapter.ipv6.push(Address {
                    address: ipv6(ip.sin6_addr.s6_addr).to_string(),
                    prefix,
                    scope: Some(ip.sin6_scope_id),
                });
            }
            _ => {}
        }
    }
    services(&store, &mut adapters);
    Ok(Snapshot {
        adapters: adapters.into_values().collect(),
    })
}

/// SystemConfiguration's Hardware Interfaces by BSD Name.
pub fn interfaces() -> BTreeMap<String, Interface> {
    get_interfaces()
        .iter()
        .filter_map(|interface| {
            let known = Interface {
                kind: interface.interface_type(),
                label: interface.display_name().map(|name| name.to_string()),
            };
            Some((interface.bsd_name()?.to_string(), known))
        })
        .collect()
}

/// An IPv6 Address Without the Scope the Kernel Embeds in a Link-Local One.
pub fn ipv6(mut bytes: [u8; 16]) -> Ipv6Addr {
    if Ipv6Addr::from(bytes).is_unicast_link_local() {
        bytes[2..4].fill(0);
    }
    Ipv6Addr::from(bytes)
}

/* === Private Functions === */

fn adapter(name: &str, flags: u32, store: &Store, interface: Option<&Interface>) -> Adapter {
    let kind = if flags & libc::IFF_LOOPBACK as u32 != 0 {
        AdapterKind::Loopback
    } else {
        match interface.and_then(|interface| interface.kind.as_ref()) {
            Some(SCNetworkInterfaceType::IEEE80211) => AdapterKind::Wifi,
            Some(SCNetworkInterfaceType::Ethernet) => AdapterKind::Ethernet,
            Some(SCNetworkInterfaceType::WWAN | SCNetworkInterfaceType::Modem) => AdapterKind::Cellular,
            _ => AdapterKind::Virtual,
        }
    };
    // An Unplugged Interface Keeps IFF_RUNNING on macOS; Only configd Knows Its Link.
    let running = flags & libc::IFF_UP as u32 != 0 && flags & libc::IFF_RUNNING as u32 != 0;
    let up = running && store.link(name).unwrap_or(true);
    Adapter {
        id: name.into(),
        name: name.into(),
        description: interface.and_then(|interface| interface.label.clone()).unwrap_or_else(|| name.into()),
        kind: kind.as_str().into(),
        mac: None,
        status: if up { AdapterStatus::Up } else { AdapterStatus::Down }.as_str().into(),
        mtu: 0,
        speed_bps: None,
        ipv4: Vec::new(),
        ipv6: Vec::new(),
        gateways: Vec::new(),
        dns_servers: Vec::new(),
        dhcp: None,
        primary: false,
    }
}

/// The MTU and Speed of One Interface; if_data64 Holds Speeds Past the 4.3 Gbit/s getifaddrs Can Report.
fn link_data(index: u16) -> Option<(u32, u64)> {
    let mut name = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, i32::from(index)];
    let mut size = 0;
    // SAFETY: A Null Buffer Asks Only for the Required Size.
    if unsafe { libc::sysctl(name.as_mut_ptr(), 6, null_mut(), &mut size, null_mut(), 0) } != 0 {
        return None;
    }
    let mut bytes = vec![0u8; size];
    // SAFETY: The Buffer Holds `size` Writable Bytes.
    if unsafe { libc::sysctl(name.as_mut_ptr(), 6, bytes.as_mut_ptr().cast(), &mut size, null_mut(), 0) } != 0
        || size < mem::size_of::<libc::if_msghdr2>()
    {
        return None;
    }
    // SAFETY: The First Message of an Interface List Is Its if_msghdr2, and the Buffer Holds All of It.
    let message = unsafe { bytes.as_ptr().cast::<libc::if_msghdr2>().read_unaligned() };
    (i32::from(message.ifm_type) == libc::RTM_IFINFO2).then_some((message.ifm_data.ifi_mtu, message.ifm_data.ifi_baudrate))
}

/// Add the Routers, DNS Servers and DHCP State of Every Active Network Service to Its Interface.
fn services(store: &Store, adapters: &mut BTreeMap<String, Adapter>) {
    let mut active = BTreeMap::new();
    for key in store.keys("State:/Network/Service/[^/]+/IPv[46]") {
        let Some(entry) = store.get(&key) else {
            continue;
        };
        let (Some(service), Some(interface)) = (key.split('/').nth(3), entry.text("InterfaceName")) else {
            continue;
        };
        if let Some(adapter) = adapters.get_mut(&interface)
            && let Some(router) = entry.text("Router")
        {
            let router = router.split('%').next().unwrap_or_default().to_owned();
            if !adapter.gateways.contains(&router) {
                adapter.gateways.push(router);
            }
        }
        active.insert(service.to_owned(), interface);
    }
    for (service, interface) in active {
        let Some(adapter) = adapters.get_mut(&interface) else {
            continue;
        };
        let servers = |domain: &str| {
            store.get(&format!("{domain}:/Network/Service/{service}/DNS")).map(|dns| dns.texts("ServerAddresses")).unwrap_or_default()
        };
        // Servers the User Configured Replace the Ones the Network Handed Out.
        let configured = servers("Setup");
        adapter.dns_servers.extend(if configured.is_empty() { servers("State") } else { configured });
        let leased = store.get(&format!("State:/Network/Service/{service}/DHCP")).is_some();
        adapter.dhcp = Some(leased || adapter.dhcp == Some(true));
    }
    for family in ["IPv4", "IPv6"] {
        let primary = store.get(&format!("State:/Network/Global/{family}")).and_then(|global| global.text("PrimaryInterface"));
        if let Some(adapter) = primary.and_then(|interface| adapters.get_mut(&interface)) {
            adapter.primary = true;
        }
    }
}

fn probe(error: impl std::fmt::Display) -> Error {
    Error::Invalid(format!("Read Adapters: Retry Once the Network Stack Answers: {error}"))
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_local_addresses_lose_their_embedded_scope() {
        let mut address = "fe80::1".parse::<Ipv6Addr>().unwrap().octets();
        address[3] = 4;
        assert_eq!(ipv6(address).to_string(), "fe80::1");
        assert_eq!(ipv6("2001:db8::1".parse::<Ipv6Addr>().unwrap().octets()).to_string(), "2001:db8::1");
    }

    #[test]
    fn the_inventory_reads_the_loopback_interface() {
        let adapters = snapshot(Duration::from_secs(1)).unwrap().adapters;
        let loopback = adapters.iter().find(|adapter| adapter.id == "lo0").unwrap();
        assert_eq!((loopback.kind.as_str(), loopback.status.as_str()), ("loopback", "up"));
        assert_eq!(loopback.mtu, 16_384);
        assert!(loopback.ipv4.iter().any(|address| address.address == "127.0.0.1" && address.prefix == 8));
        assert!(adapters.iter().filter(|adapter| adapter.primary).all(|adapter| adapter.status == "up" && adapter.mac.is_some()));
    }
}
