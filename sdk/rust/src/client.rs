/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Client

/* === Modules === */

mod connection;
mod handles;
pub(crate) mod mutations;
mod pairing;
pub(crate) mod queries;
mod reactions;
mod reconnect;
mod runs;
#[allow(dead_code, reason = "The Workspace Client Compiles This Same Internal Schema Decoder")]
mod schemas;
#[rustfmt::skip]
#[allow(dead_code, reason = "The Shared Generator Emits the Complete Internal Transport")]
pub(crate) mod resources;
#[rustfmt::skip]
#[allow(unused_imports, reason = "The Shared Generator Emits the Complete Internal Type Inventory")]
mod types;

/* === Re-Exports === */

pub(crate) use ::harmos::sdk::client::{CallOptions, Watching};
pub use connection::{ConnectionSettings, connect, connect_with};
pub use dokime_protocol::host::{ExecutionState, ResultStatus};
pub use handles::{
    Attribution, Case, Cycle, CyclesQuery, Execution, ExecutionsQuery, Outcome, PluginRegisterOptions, Progress, ProgressStream,
    RegisteredPlugin,
};
pub use mutations::{
    ArtifactCreateOptions, CaseCreateOptions, CycleCreateOptions, CycleSealOptions, ExecutionCreateOptions, ExecutionSealOptions,
    ExecutionStartOptions, ExecutionStopOptions, NoteCreateOptions,
};
pub use pairing::{PAIRING_BYTES, Pairing};
pub use queries::{Follow, RecordRow, Records, SampleRow, Samples, Selector};
pub use reactions::SampleReaction;
pub(crate) use resources::*;
pub use runs::{Answers, PromptAnswer, RunOptions};
pub(crate) use types::*;

pub(crate) use schemas::FrozenSchemaCache;

pub(crate) use ::harmos::sdk::ClientSettings;

/* === Imports === */

// Standard Library Imports
use std::{sync::Arc, time::Duration};

// Third Party Imports
use tonic::transport::Channel;

// Local Imports

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

// A Thin Typed Client over Harmos's Generated-Message Transport.
#[derive(Clone)]
pub struct Client {
    resources: resources::Root,
    context: CallOptions,
    operator: String,
    reconnect_timeout: Duration,
    lifetime: Arc<handles::Lifetime>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Client {
    pub(crate) fn from_channel(channel: Channel, settings: ClientSettings) -> Result<Self, tonic::Status> {
        let transport = ::harmos::sdk::Client::new(channel, settings)?;
        let resources = resources::Root::new(transport.transport_handle());
        Ok(Self {
            resources,
            context: CallOptions::default(),
            operator: String::new(),
            reconnect_timeout: connection::RECONNECT_TIMEOUT,
            lifetime: Arc::new(handles::Lifetime::default()),
        })
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
