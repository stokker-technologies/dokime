/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Network Changes From the Kernel's Event Socket and the Default Route configd Elected

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeMap;
use std::io;
use std::mem;
use std::net::Ipv4Addr;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::Duration;

// Third Party Imports

// Local Imports
use crate::collectors::network::{Change, PENDING_CHANGES, Pending};
use crate::platform::macos::adapters::ipv6;
use crate::platform::macos::store::Store;
use dokime::{Error, Result};

/* === Constants === */

// From <sys/kern_event.h> and <net/net_kev.h>.
const SIOCSKEVFILT: libc::c_ulong = 0x800c_6502;
const KEV_VENDOR_APPLE: u32 = 1;
const KEV_NETWORK_CLASS: u32 = 1;
const KEV_INET_SUBCLASS: u32 = 1;
const KEV_INET_NEW_ADDR: u32 = 1;
const KEV_INET_CHANGED_ADDR: u32 = 2;
const KEV_INET_ADDR_DELETED: u32 = 3;
const KEV_DL_SUBCLASS: u32 = 2;
const KEV_DL_IF_DETACHED: u32 = 11;
const KEV_DL_LINK_OFF: u32 = 12;
const KEV_DL_LINK_ON: u32 = 13;
const KEV_INET6_SUBCLASS: u32 = 6;
const KEV_INET6_NEW_USER_ADDR: u32 = 1;
const KEV_INET6_ADDR_DELETED: u32 = 3;
const KEV_INET6_NEW_RTADV_ADDR: u32 = 5;

/// Six Header Words, Then the Interface Family, Unit and Name, Then the Address.
const HEADER: usize = 24;
const UNIT: usize = HEADER + 4;
const NAME: usize = HEADER + 8;
const ADDRESS: usize = NAME + libc::IFNAMSIZ;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Link and Address Changes Read From a Nonblocking Kernel Event Socket, Default-Route Changes From configd.
pub struct Notifications {
    socket: OwnedFd,
    primary: Option<String>,
    pending: Pending,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Notifications {
    /// Watch Changes From the Given Link States On; a Link Change Repeating Its Known State Is No Change.
    pub fn new(links: BTreeMap<String, bool>) -> Result<Self> {
        // SAFETY: Creating a Socket Has No Preconditions; the Descriptor Is Owned Immediately Below.
        let descriptor = unsafe { libc::socket(libc::PF_SYSTEM, libc::SOCK_RAW, libc::SYSPROTO_EVENT) };
        if descriptor < 0 {
            return Err(native_error());
        }
        // SAFETY: The Descriptor Is Valid and Owned by Nothing Else.
        let socket = unsafe { OwnedFd::from_raw_fd(descriptor) };
        // Vendor, Class and Subclass; Zero Admits Every Subclass.
        let filter = [KEV_VENDOR_APPLE, KEV_NETWORK_CLASS, 0];
        // SAFETY: The Filter Is a Live kev_request, and Both fcntl Calls Take Only Integers.
        let configured = unsafe {
            libc::ioctl(socket.as_raw_fd(), SIOCSKEVFILT, filter.as_ptr()) == 0
                && libc::fcntl(socket.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) == 0
                && libc::fcntl(socket.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) == 0
        };
        if !configured {
            return Err(native_error());
        }
        let primary = Store::open().and_then(|store| store.primary_interface());
        Ok(Self {
            socket,
            primary,
            pending: Pending::new(links),
        })
    }

    /// Seed Unobserved Links From the First Configured Collection Probe.
    pub fn seed(&mut self, links: BTreeMap<String, bool>) {
        self.pending.seed(links);
    }

    /// Read Every Waiting Event, Then Take the Oldest Queued Change.
    pub fn take(&mut self) -> Result<Option<Change>> {
        let mut bytes = [0u8; 1_024];
        for _ in 0..PENDING_CHANGES {
            // SAFETY: The Buffer Holds `bytes.len()` Writable Bytes.
            let received = unsafe { libc::recv(self.socket.as_raw_fd(), bytes.as_mut_ptr().cast(), bytes.len(), 0) };
            if received < 0 {
                let error = io::Error::last_os_error();
                match error.kind() {
                    io::ErrorKind::Interrupted => continue,
                    io::ErrorKind::WouldBlock => {
                        self.route();
                        return self.pending.pop();
                    }
                    _ => return Err(native_error()),
                }
            }
            if let Some((change, up)) = decode(&bytes[..received as usize]) {
                self.pending.push(change, up);
            }
        }
        self.pending.fail();
        self.pending.pop()
    }

    /// Queue a Change When the Default Route Moved Since the Previous Read.
    fn route(&mut self) {
        let primary = Store::open().and_then(|store| store.primary_interface());
        if primary == self.primary {
            return;
        }
        let previous = mem::replace(&mut self.primary, primary);
        if let Some(interface) = self.primary.clone().or(previous) {
            self.pending.push(Change::new("default_route_changed", interface, None), None);
        }
    }
}

/* === Public Functions === */

/// Whether macOS Elected a Default Route, Which It Withholds Until a Captive Network Is Signed In to; No Own Traffic.
pub fn internet(_: Duration) -> Option<bool> {
    Some(Store::open()?.primary_interface().is_some())
}

/* === Private Functions === */

fn native_error() -> Error {
    Error::Invalid(format!("Watch Network Changes: {}; Restart the Plugin", io::Error::last_os_error()))
}

/// The Change One Kernel Event Reports and, for a Link Change, Whether the Link Is Up; Other Events Are None.
fn decode(bytes: &[u8]) -> Option<(Change, Option<bool>)> {
    let word = |offset: usize| Some(u32::from_ne_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?));
    let (subclass, code) = (word(12)?, word(20)?);
    let kind = match (subclass, code) {
        (KEV_DL_SUBCLASS, KEV_DL_LINK_ON) => "link_up",
        (KEV_DL_SUBCLASS, KEV_DL_LINK_OFF | KEV_DL_IF_DETACHED) => "link_down",
        (KEV_INET_SUBCLASS, KEV_INET_NEW_ADDR | KEV_INET_CHANGED_ADDR) => "address_added",
        (KEV_INET_SUBCLASS, KEV_INET_ADDR_DELETED) | (KEV_INET6_SUBCLASS, KEV_INET6_ADDR_DELETED) => "address_removed",
        (KEV_INET6_SUBCLASS, KEV_INET6_NEW_USER_ADDR..=KEV_INET6_NEW_RTADV_ADDR) => "address_added",
        _ => return None,
    };
    let name = bytes.get(NAME..ADDRESS)?;
    let name = String::from_utf8_lossy(name.split(|byte| *byte == 0).next()?).into_owned();
    let address = match subclass {
        KEV_INET_SUBCLASS => Some(Ipv4Addr::from(<[u8; 4]>::try_from(bytes.get(ADDRESS..ADDRESS + 4)?).ok()?).to_string()),
        // A sockaddr_in6 Holds Its Address After Eight Bytes.
        KEV_INET6_SUBCLASS => Some(ipv6(bytes.get(ADDRESS + 8..ADDRESS + 24)?.try_into().ok()?).to_string()),
        _ => None,
    };
    let up = (subclass == KEV_DL_SUBCLASS).then_some(kind == "link_up");
    Some((Change::new(kind, format!("{name}{}", word(UNIT)?), address), up))
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    fn event(subclass: u32, code: u32, data: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for word in [0, KEV_VENDOR_APPLE, KEV_NETWORK_CLASS, subclass, 7, code, 0, 5] {
            bytes.extend(u32::to_ne_bytes(word));
        }
        bytes.extend(b"en\0\0\0\0\0\0\0\0\0\0\0\0\0\0");
        bytes.extend(data);
        bytes
    }

    #[test]
    fn kernel_events_name_their_interface_and_address() {
        let mut address = [0u8; 28];
        address[8..24].copy_from_slice(&"2001:db8::9".parse::<std::net::Ipv6Addr>().unwrap().octets());
        let change = |kind, address: Option<&str>| Change::new(kind, "en5".into(), address.map(str::to_owned));
        assert_eq!(decode(&event(KEV_DL_SUBCLASS, KEV_DL_LINK_ON, &[])), Some((change("link_up", None), Some(true))));
        assert_eq!(decode(&event(KEV_DL_SUBCLASS, KEV_DL_LINK_OFF, &[])), Some((change("link_down", None), Some(false))));
        assert_eq!(
            decode(&event(KEV_INET_SUBCLASS, KEV_INET_ADDR_DELETED, &[192, 0, 2, 9])),
            Some((change("address_removed", Some("192.0.2.9")), None))
        );
        assert_eq!(
            decode(&event(KEV_INET6_SUBCLASS, KEV_INET6_NEW_USER_ADDR, &address)),
            Some((change("address_added", Some("2001:db8::9")), None))
        );
        assert_eq!(decode(&event(KEV_DL_SUBCLASS, 1, &[])), None);
        assert_eq!(decode(&event(KEV_INET_SUBCLASS, KEV_INET_NEW_ADDR, &[])), None);
    }

    #[test]
    fn an_idle_socket_reports_no_change() {
        let mut notifications = Notifications::new(BTreeMap::new()).unwrap();
        while notifications.take().unwrap().is_some() {}
    }
}
