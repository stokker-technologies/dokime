/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Host Traceability: The Computer and Each Network Adapter, Recorded on Every Execution

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::time::Duration;

// Third Party Imports
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};

// Local Imports
use crate::adapters::{self, Adapter, AdapterKind};
use crate::settings::NETWORK_PROBE_TIMEOUT;
use dokime::operations::Context;
use dokime::plugin::Traceability;
use dokime::{Metadata, TraceabilityEntry, Value, value};

/* === Constants === */

const HOST: &str = "Host";
const BYTES_PER_GIGABYTE: f64 = (1_u64 << 30) as f64;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// The Host Section and One Section per Connected Network Adapter, Read Once per Plugin Start.
pub fn contribution() -> Traceability {
    Traceability::new(async |ctx: &Context| {
        let timeout = ctx.setting::<Duration>(NETWORK_PROBE_TIMEOUT).await?;
        let mut entries = tokio::task::spawn_blocking(machine)
            .await
            .map_err(|error| dokime::Error::Invalid(format!("Read Host Traceability: {error}; Restart the Plugin")))?;
        entries.extend(adapters::snapshot(timeout).await?.adapters.iter().filter(|adapter| connected(adapter)).flat_map(network));
        Ok(entries)
    })
}

/* === Private Functions === */

/// The Computer's Name, Operating System, Processor and Memory.
fn machine() -> Vec<TraceabilityEntry> {
    let refresh =
        RefreshKind::nothing().with_cpu(CpuRefreshKind::nothing().with_frequency()).with_memory(MemoryRefreshKind::nothing().with_ram());
    let system = System::new_with_specifics(refresh).ok();
    let cpus = system.as_ref().map_or(&[][..], System::cpus);
    let mut entries = Vec::new();
    let mut push = |identifier: &str, label: &str, value: Option<Value>, unit: &str| {
        if let Some(value) = value {
            entries.push(entry(&format!("host.{identifier}"), label, value, unit, HOST));
        }
    };
    push("hostname", "Hostname", System::host_name().ok().map(text), "");
    push("os", "Operating System", System::long_os_version().ok().map(text), "");
    push("kernel", "Kernel", System::kernel_long_version().ok().map(text), "");
    push("architecture", "Architecture", Some(text(System::cpu_arch())), "");
    push("cpu", "CPU", cpus.first().map(|cpu| text(cpu.brand().trim().to_owned())), "");
    push("cores", "CPU Cores", System::physical_core_count().ok().map(|cores| integer(cores as u64)), "");
    push("threads", "Logical Processors", (!cpus.is_empty()).then(|| integer(cpus.len() as u64)), "");
    let frequency = cpus.iter().map(sysinfo::Cpu::frequency).max().filter(|frequency| *frequency > 0);
    push("frequency", "CPU Frequency", frequency.map(|megahertz| number(rounded(megahertz as f64 / 1_000.0, 100.0))), "GHz");
    let memory = system.as_ref().map(System::total_memory).filter(|bytes| *bytes > 0);
    push("memory", "Memory", memory.map(|bytes| number(rounded(bytes as f64 / BYTES_PER_GIGABYTE, 10.0))), "GB");
    entries
}

/// Windows Already Filters the Inventory and Accepts Either Address Family.
fn connected(adapter: &Adapter) -> bool {
    let up_or_ipv4 = adapter.status == adapters::AdapterStatus::Up.as_str() || !adapter.ipv4.is_empty();
    if cfg!(windows) {
        up_or_ipv4 || !adapter.ipv6.is_empty()
    } else {
        up_or_ipv4 && !adapter.is(AdapterKind::Loopback) && !adapter.is(AdapterKind::Virtual)
    }
}

/// One Adapter's Section: Its Kind, Addresses, Routing and Link.
fn network(adapter: &Adapter) -> Vec<TraceabilityEntry> {
    let key: String = adapter.id.chars().map(|character| if character.is_ascii_alphanumeric() { character } else { '_' }).collect();
    let section = if adapter.name.is_empty() { adapter.description.as_str() } else { adapter.name.as_str() };
    let addresses = |addresses: &[adapters::Address]| {
        addresses.iter().map(|address| format!("{}/{}", address.address, address.prefix)).collect::<Vec<_>>()
    };
    let fields = [
        ("description", "Description", (!adapter.description.is_empty()).then(|| text(adapter.description.clone())), ""),
        ("kind", "Kind", Some(text(kind(&adapter.kind).into())), ""),
        ("mac", "MAC Address", adapter.mac.clone().map(text), ""),
        ("ipv4", "IPv4", list(addresses(&adapter.ipv4)), ""),
        ("ipv6", "IPv6", list(addresses(&adapter.ipv6)), ""),
        ("gateways", "Gateways", list(adapter.gateways.clone()), ""),
        ("dns", "DNS Servers", list(adapter.dns_servers.clone()), ""),
        ("dhcp", "DHCP", adapter.dhcp.map(|dhcp| Value { kind: Some(value::Kind::Boolean(dhcp)) }), ""),
        ("speed", "Link Speed", adapter.speed_bps.filter(|speed| *speed > 0).map(|speed| number(speed as f64 / 1_000_000.0)), "Mb/s"),
    ];
    fields
        .into_iter()
        .filter_map(|(identifier, label, value, unit)| {
            value.map(|value| entry(&format!("network.{key}.{identifier}"), label, value, unit, section))
        })
        .collect()
}

fn kind(kind: &str) -> &'static str {
    match kind {
        "ethernet" => "Ethernet",
        "wifi" => "Wi-Fi",
        "cellular" => "Cellular",
        "virtual" => "Virtual",
        _ => "Other",
    }
}

fn entry(identifier: &str, label: &str, value: Value, unit: &str, section: &str) -> TraceabilityEntry {
    TraceabilityEntry {
        metadata: Some(Metadata {
            identifier: identifier.into(),
            label: label.into(),
            ..Default::default()
        }),
        value: Some(value),
        unit: unit.into(),
        section: section.into(),
        ..Default::default()
    }
}

fn rounded(value: f64, scale: f64) -> f64 {
    (value * scale).round() / scale
}

fn text(text: String) -> Value {
    Value { kind: Some(value::Kind::Text(text)) }
}

fn number(number: f64) -> Value {
    Value { kind: Some(value::Kind::Number(number)) }
}

fn integer(integer: u64) -> Value {
    Value {
        kind: Some(value::Kind::UnsignedInteger(integer)),
    }
}

/// A List of Texts, Absent When Empty.
fn list(values: Vec<String>) -> Option<Value> {
    (!values.is_empty()).then(|| Value {
        kind: Some(value::Kind::List(dokime::ValueList {
            values: values.into_iter().map(text).collect(),
        })),
    })
}

/* === Tests === */

#[cfg(all(test, windows))]
#[test]
fn an_ipv6_only_virtual_adapter_contributes_to_traceability() {
    let adapter = Adapter {
        kind: AdapterKind::Virtual.as_str().into(),
        ipv6: vec![adapters::Address {
            address: "2001:db8::1".into(),
            prefix: 64,
            scope: Some(0),
        }],
        ..Default::default()
    };
    assert!(connected(&adapter));
}
