/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// CPU Load Operations and the Load Control Stream Their Holds Publish

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::future;
use std::sync::Arc;
use std::time::Duration;

// Third Party Imports
use tokio::sync::broadcast::error::RecvError;

// Local Imports
use crate::Host;
use crate::collectors::cpu::Load;
use crate::collectors::cpu::hold::{self, LoadControl, LoadHold, LoadSummary};
use crate::collectors::cpu::sampling::Sampler;
use crate::domain::telemetry::{LoadFlopsControl, LoadPercentControl};
use crate::settings::{self, CpuLoad};
use dokime::operations::{Context, Operation};
use dokime::plugin::{PluginStream, Producer, Publisher, Stream};
use dokime::{Error, Result, Visibility};

/* === Constants === */

pub const LOAD: &str = "host.cpu.load";
pub const LOAD_HOLD: &str = "host.cpu.load.hold";

/// A Load Read May Calibrate First, Which Takes at Most the One-Second Calibration Window.
const LOAD_BUDGET: Duration = Duration::from_secs(2);

/// A Hold Runs Until Cancelled.
const HOLD_BUDGET: Duration = Duration::from_secs(1 << 32);

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Read the Calibrated CPU Capacity and Current Utilization.
#[derive(dokime::Message)]
#[dokime(package = "host")]
pub struct LoadRead {}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Declare the Load Control Stream and the Public CPU Load Operations.
pub fn catalog() -> Result<(Vec<PluginStream>, Vec<Operation>)> {
    let percent = Stream {
        producer: Some(Producer::new(publish_percent)),
        ..Stream::<LoadPercentControl>::new(LoadPercentControl::STREAM, LoadPercentControl::LABEL)
    };
    let flops = Stream {
        producer: Some(Producer::new(publish_flops)),
        ..Stream::<LoadFlopsControl>::new(LoadFlopsControl::STREAM, LoadFlopsControl::LABEL)
    };
    let load = Operation {
        policy: Some(settings::policy(LOAD_BUDGET, Duration::ZERO)),
        description: "Report the Calibrated CPU Capacity, Current Utilization and Their Product.".into(),
        ..Operation::new(LOAD, Visibility::Public, read)
    };
    let load_hold = Operation {
        policy: Some(settings::policy(HOLD_BUDGET, settings::CPU_LOAD_CANCELLATION_GRACE)),
        description: "Hold a CPU Utilization or Throughput Target Until Cancelled, Publishing Each Controller Period.".into(),
        ..Operation::new(LOAD_HOLD, Visibility::Public, load_hold)
    };
    Ok((vec![percent.into(), flops.into()], vec![load, load_hold]))
}

/* === Private Functions === */

async fn read(ctx: &Context, _: LoadRead) -> Result<Load> {
    ctx.plugin::<Arc<Host>>()?.cpu.load(ctx).await
}

async fn load_hold(ctx: &Context, request: LoadHold) -> Result<LoadSummary> {
    crate::journal::Journal::new(ctx).check().await?;
    let cpu = &ctx.plugin::<Arc<Host>>()?.cpu;
    let settings = CpuLoad::read(ctx).await?;
    let capacity_gflops = cpu.capacity_gflops(ctx).await?;
    let period = settings.sample_period;
    let sampler = tokio::task::spawn_blocking(move || Sampler::start(capacity_gflops, period))
        .await
        .map_err(|error| Error::Invalid(format!("Hold CPU Load: {error}; Restart the Plugin")))??;
    let source = sampler.source();
    let cancel = async {
        ctx.cancelled().await;
    };
    hold::hold(request, settings, source, cancel, |row| {
        cpu.publish(row);
        future::ready(Ok(()))
    })
    .await
}

/// Forward Every Percent Hold's Controller Rows While the Stream Has Demand.
async fn publish_percent(ctx: &dokime::templates::Context, publisher: Publisher<LoadPercentControl>) -> Result<()> {
    let mut rows = ctx.plugin::<Arc<Host>>()?.cpu.subscribe();
    loop {
        match rows.recv().await {
            Ok(LoadControl::Percent(row)) => publisher.publish(row).await?,
            Ok(LoadControl::Flops(_)) | Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => return Ok(()),
        }
    }
}

/// Forward Every FLOP/s Hold's Controller Rows While the Stream Has Demand.
async fn publish_flops(ctx: &dokime::templates::Context, publisher: Publisher<LoadFlopsControl>) -> Result<()> {
    let mut rows = ctx.plugin::<Arc<Host>>()?.cpu.subscribe();
    loop {
        match rows.recv().await {
            Ok(LoadControl::Flops(row)) => publisher.publish(row).await?,
            Ok(LoadControl::Percent(_)) | Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => return Ok(()),
        }
    }
}

/* === Tests === */
