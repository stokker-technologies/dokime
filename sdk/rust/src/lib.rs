/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Rust Plugin Authoring and Typed Protocol Clients.

/* === Modules === */

#[rustfmt::skip]
// The Native Policies Below Shadow the Wire Policies This Generated List Names.
#[allow(unused_imports)]
mod exports;
mod wire {
    pub(crate) use dokime_protocol::{host, model, plugin};
}

mod authoring;
mod capture;
pub mod client;
mod columns;
mod configuration;
mod context;
mod fields;
mod follow;
mod inputs;
pub mod operations;
mod parameters;
mod payload;
pub mod templates;
// The Generated Host Requests; `host` Is the Public Home of Host Types Whose Names a Library Type Shares.
#[rustfmt::skip]
#[path = "host.rs"]
mod requests;
mod message;
mod operation;
pub mod pages;
pub mod plugin;
pub mod prelude;
mod prompt;
mod resource;
mod rows;
mod stream;
mod suite;
pub mod sync;
mod template;
pub mod testing;
mod traceability;
mod transfers;

/* === Re-Exports === */

pub use ::harmos::sdk::plugin::Lane;
pub use ::harmos::sdk::untyped;
pub use ::harmos::sdk::{Error, Result};
pub use client::{
    Answers, Attribution, Case, Client, ConnectionSettings, Cycle, Execution, Outcome, Progress, ProgressStream, PromptAnswer, RunOptions,
    connect, connect_with,
};
pub use client::{PAIRING_BYTES, Pairing, RegisteredPlugin, ResultStatus};
use context::Context;
pub use dokime_derive::{Message, Parameters, Prompt, Record, Stream};
pub use dokime_protocol::documents;
pub use exports::*;
pub use operations::{OperationPolicy, RetryPolicy, Secret, Setting, SettingKind, SettingType};
pub use parameters::{ParameterType, Parameters};
pub use payload::Payload;

pub use plugin::Plugin;
pub use prompt::Prompt;
pub use rows::{Named, Record, RecordType, Row, RowField, Stream};
pub use suite::Suite;
pub use transfers::{ArtifactContent, ArtifactFile};

/* === Imports === */

// Standard Library Imports

// Third Party Imports
extern crate self as dokime;

// Local Imports

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

// Protobuf Data with the Harmos Descriptor Contract.
pub trait Message: ::harmos::sdk::Message {}

/* === Implementations === */

impl Message for () {}

/* === Public Functions === */

/* === Private Functions === */

// Dependencies used by the Harmos data derives, including when renamed by a consumer.
#[doc(hidden)]
pub mod encoding {
    /* === Modules === */

    /* === Re-Exports === */

    pub mod contract {
        pub use ::harmos::sdk::Message;
    }
    /// What `derive(Parameters)` builds its declarations from.
    pub mod parameters {
        pub use crate::parameters::{combined, parameter, read, reference, stated, swept};
    }
    pub use crate::message::Wire;
    pub use ::harmos::sdk::encoding::*;

    /* === Imports === */

    // Standard Library Imports

    // Third Party Imports

    // Local Imports

    /* === Constants === */

    /* === Macros === */

    /* === Type Aliases === */

    /* === Structs === */

    /* === Enums === */

    /* === Traits === */

    /* === Implementations === */

    /* === Public Functions === */

    /* === Private Functions === */

    /* === Tests === */
}

/* === Tests === */
