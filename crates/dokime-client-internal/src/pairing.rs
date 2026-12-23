/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Pairing Files a Host Exports

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::net::{IpAddr, SocketAddr};

// Third Party Imports
use dokime::Pairing;
use tonic::Status;

// Local Imports
use crate::{
    AccessListenerGetOptions, AccessListenerSetOptions, AccessPairingsCreateOptions, CallOptions, Client, ListenerValue, StatusGetOptions,
};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Creates a Pairing Named `label` and Returns Its File With the New Pairing's Id.
///
/// A listener that is not bound is enabled on its saved address first, so the file always names a live endpoint.
pub async fn create_pairing(client: &Client, context: &CallOptions, label: String) -> Result<(Pairing, String), Status> {
    let current = client.access.listener.get_with(AccessListenerGetOptions { context: context.clone() }).await?;
    let mut value = current.value.ok_or_else(|| Status::internal("Host Did Not Report Listener Settings"))?;
    let mut bound = current.bound_endpoint;
    if bound.is_empty() {
        value.enabled = true;
        bound = client
            .access
            .listener
            .set_with(value.clone(), current.revision, AccessListenerSetOptions { context: context.clone() })
            .await?
            .bound_endpoint;
    }
    let endpoints = pairing_endpoints(&bound, &value.certificate_names).map_err(Status::failed_precondition)?;
    let status = client.status.get_with(StatusGetOptions { context: context.clone() }).await?;
    let identity = status.status.and_then(|status| status.identity).ok_or_else(|| Status::internal("Host Did Not Report Its Identity"))?;
    let created = client.access.pairings.create_with(label, AccessPairingsCreateOptions { context: context.clone() }).await?;
    let pairing = created.pairing.ok_or_else(|| Status::internal("Host Did Not Report the Created Pairing"))?;
    let file = Pairing {
        version: Pairing::VERSION,
        endpoints,
        backend_identifier: identity.host_id,
        label: pairing.label,
        certificate_pem: Some(created.pinned_certificate_pem),
        access_key: Some(created.credential),
    };
    Ok((file, pairing.id))
}

/// Moves a Listener to `endpoint` and names its address in the certificate, so clients that dial that address can verify it.
///
/// A wildcard names no address of its own; its network names must be added separately.
pub fn move_listener(value: &mut ListenerValue, endpoint: String) {
    if let Ok(address) = endpoint.parse::<SocketAddr>() {
        let name = address.ip().to_string();
        if !address.ip().is_unspecified() && !value.certificate_names.contains(&name) {
            value.certificate_names.push(name);
        }
    }
    value.endpoint = endpoint;
}

/// Clients verify the pinned certificate against the host they dial, so only certificate names can pass TLS.
/// A wildcard bind advertises each certificate name of its address family, network names before loopback ones.
pub fn pairing_endpoints(bound: &str, certificate_names: &[String]) -> Result<Vec<String>, String> {
    let address: SocketAddr = bound
        .strip_prefix("https://")
        .unwrap_or(bound)
        .parse()
        .map_err(|_| "Enable the Remote Access Listener, Then Export Again".to_owned())?;
    let wildcard = address.ip().is_unspecified();
    let (mut network, mut loopback) = (Vec::new(), Vec::new());
    for name in certificate_names {
        let (endpoint, local) = match name.parse::<IpAddr>() {
            Ok(ip) if !ip.is_unspecified() && (ip == address.ip() || wildcard && ip.is_ipv4() == address.is_ipv4()) => {
                (format!("https://{}", SocketAddr::new(ip, address.port())), ip.is_loopback())
            }
            Err(_) if wildcard && !name.contains('*') => {
                (format!("https://{name}:{}", address.port()), name.eq_ignore_ascii_case("localhost"))
            }
            _ => continue,
        };
        let group = if local { &mut loopback } else { &mut network };
        if !group.contains(&endpoint) {
            group.push(endpoint);
        }
    }
    network.extend(loopback);
    if network.is_empty() {
        let target = if wildcard { "This Host's Network Address or Name".to_owned() } else { address.ip().to_string() };
        return Err(format!("Add {target} to the Remote Access Certificate Names, Then Export Again"));
    }
    Ok(network)
}

/* === Private Functions === */

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{move_listener, pairing_endpoints};
    use crate::ListenerValue;

    #[test]
    fn moved_listener_is_reachable_at_its_network_address() {
        let mut value = ListenerValue {
            enabled: true,
            endpoint: "127.0.0.1:0".into(),
            certificate_names: vec!["localhost".into(), "127.0.0.1".into()],
        };
        move_listener(&mut value, "192.168.1.20:8765".into());
        assert_eq!(pairing_endpoints(&value.endpoint, &value.certificate_names).unwrap(), ["https://192.168.1.20:8765"]);

        let names = value.certificate_names.clone();
        move_listener(&mut value, "0.0.0.0:8765".into());
        assert_eq!(value.certificate_names, names);
    }

    #[test]
    fn wildcard_binds_advertise_certificate_names_network_first() {
        let names = ["localhost", "127.0.0.1", "::1", "lab-pc", "192.168.1.20", "*.lab"].map(String::from);
        assert_eq!(
            pairing_endpoints("https://0.0.0.0:8765", &names).unwrap(),
            ["https://lab-pc:8765", "https://192.168.1.20:8765", "https://localhost:8765", "https://127.0.0.1:8765"]
        );
        assert_eq!(pairing_endpoints("https://192.168.1.20:8765", &names).unwrap(), ["https://192.168.1.20:8765"]);
        assert!(pairing_endpoints("https://10.0.0.5:8765", &names).unwrap_err().contains("10.0.0.5"));
        assert!(pairing_endpoints("", &names).is_err());
    }
}
