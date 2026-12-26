/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Host System Observer: One Reading per Tick, Fanned Out by Availability

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::sync::Arc;

// Third Party Imports

// Local Imports
use crate::Host;
use crate::domain::readings::System;
use crate::domain::telemetry::{
    Battery, BatteryCycles, BatteryIdentity, BatteryTemperature, BatteryTimeToEmpty, BatteryTimeToFull, CpuCapacity, PowerPlan, Probe,
    SystemGit, SystemIdentity, SystemResources, SystemTemperature,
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

/// One System Reading per Sample, Fanned Out by Availability.
struct SystemObserver {
    host: Arc<Host>,
    started: bool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl SystemObserver {
    fn new(host: &Arc<Host>) -> Self {
        Self { host: host.clone(), started: false }
    }
}

impl Schedule for SystemObserver {
    const INTERVAL_SETTING: &'static str = settings::SYSTEM_INTERVAL;

    async fn close(&mut self) -> Result<()> {
        self.host.system.stop();
        Ok(())
    }
}

impl Observer for SystemObserver {
    type Streams = (
        Probe,
        Option<SystemIdentity>,
        Option<SystemGit>,
        Option<SystemResources>,
        Option<SystemTemperature>,
        Option<CpuCapacity>,
        Option<Battery>,
        Option<BatteryIdentity>,
        Option<BatteryTemperature>,
        Option<BatteryTimeToFull>,
        Option<BatteryTimeToEmpty>,
        Option<BatteryCycles>,
        Option<PowerPlan>,
    );

    fn streams() -> <Self::Streams as Streams>::Names {
        let mut names = Self::Streams::names();
        names.0 = Probe::named("Host System Probe", "system_probe");
        names
    }

    async fn sample(&mut self, ctx: &Context) -> Result<Self::Streams> {
        if !self.started {
            self.host.system.start()?;
            self.started = true;
        }
        Ok(rows(self.host.system.collect(ctx).await?))
    }
}

/* === Public Functions === */

/// The System Observer and Every Stream It Feeds.
pub fn catalog(host: &Arc<Host>) -> Vec<ObserverType> {
    vec![ObserverType::named(SystemObserver::streams(), {
        let host = host.clone();
        move || SystemObserver::new(&host)
    })]
}

/* === Private Functions === */

/// Each Group of a Reading Whose Fields Were All Read; the Outcome Row Always.
fn rows(reading: System) -> <SystemObserver as Observer>::Streams {
    let identity = || {
        Some(SystemIdentity {
            host_name: reading.host_name?,
            user: reading.user?,
            os_name: reading.os_name?,
            os_version: reading.os_version?,
            kernel_version: reading.kernel_version?,
            cpu_architecture: reading.cpu_architecture?,
            cpu_name: reading.cpu_name?,
            cpu_brand: reading.cpu_brand?,
            cpu_vendor_id: reading.cpu_vendor_id?,
            cpu_frequency_mhz: reading.cpu_frequency_mhz?,
            physical_cpu_count: reading.physical_cpu_count?,
            logical_cpu_count: reading.logical_cpu_count?,
        })
    };
    let git = || {
        Some(SystemGit {
            git_user_name: reading.git_user_name?,
            git_user_email: reading.git_user_email?,
        })
    };
    let resources = || {
        Some(SystemResources {
            cpu_load_percent: reading.cpu_load_percent?,
            memory_total_bytes: reading.memory_total_bytes?,
            memory_used_bytes: reading.memory_used_bytes?,
            memory_pressure_percent: reading.memory_pressure_percent?,
            memory_used_gib: reading.memory_used_gib?,
            memory_total_gib: reading.memory_total_gib?,
            system_uptime_s: reading.system_uptime_s?,
            temperature_sensor_count: reading.temperature_sensor_count?,
        })
    };
    let temperature = || {
        Some(SystemTemperature {
            max_temperature_c: reading.max_temperature_c?,
        })
    };
    let capacity = || {
        Some(CpuCapacity {
            cpu_capacity_gflops: reading.cpu_capacity_gflops?,
            cpu_load_gflops: reading.cpu_load_gflops?,
        })
    };
    let battery = || {
        Some(Battery {
            battery_percent: reading.battery_percent?,
            battery_state: reading.battery_state?,
            battery_power_plugged: reading.battery_power_plugged?,
            battery_technology: reading.battery_technology?,
            battery_state_of_charge_ratio: reading.battery_state_of_charge_ratio?,
            battery_energy_wh: reading.battery_energy_wh?,
            battery_energy_full_wh: reading.battery_energy_full_wh?,
            battery_energy_full_design_wh: reading.battery_energy_full_design_wh?,
            battery_energy_rate_w: reading.battery_energy_rate_w?,
            battery_voltage_v: reading.battery_voltage_v?,
            battery_state_of_health_ratio: reading.battery_state_of_health_ratio?,
        })
    };
    let battery_identity = || {
        Some(BatteryIdentity {
            battery_vendor: reading.battery_vendor?,
            battery_model: reading.battery_model?,
            battery_serial_number: reading.battery_serial_number?,
        })
    };
    let battery_temperature = || {
        Some(BatteryTemperature {
            battery_temperature_c: reading.battery_temperature_c?,
        })
    };
    let time_to_full = || {
        Some(BatteryTimeToFull {
            battery_time_to_full_s: reading.battery_time_to_full_s?,
        })
    };
    let time_to_empty = || {
        Some(BatteryTimeToEmpty {
            battery_time_to_empty_s: reading.battery_time_to_empty_s?,
        })
    };
    let cycles = || {
        Some(BatteryCycles {
            battery_cycle_count: reading.battery_cycle_count?,
        })
    };
    let power_plan = || {
        Some(PowerPlan {
            power_plan_name: reading.power_plan_name?,
            power_plan_guid: reading.power_plan_guid?,
            power_mode: reading.power_mode?,
            power_mode_performance_bias: reading.power_mode_performance_bias?,
        })
    };
    (
        streams::outcome(reading.probe_status, reading.probe_error),
        identity(),
        git(),
        resources(),
        temperature(),
        capacity(),
        battery(),
        battery_identity(),
        battery_temperature(),
        time_to_full(),
        time_to_empty(),
        cycles(),
        power_plan(),
    )
}

/* === Tests === */
