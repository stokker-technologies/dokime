/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use serde::{Deserialize, Serialize};

// Local Imports
use dokime_runtime::services::LocalCredential;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectRequest {
    pub target: ConnectionTarget,
    pub expected_backend_id: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionSnapshot {
    pub generation: String,
    pub phase: ConnectionPhase,
    pub endpoint: Option<String>,
    pub remote: bool,
    pub backend: Option<BackendSnapshot>,
    pub error: Option<ConnectionError>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackendSnapshot {
    pub backend_id: String,
    pub epoch: String,
    pub display_name: String,
    pub product_version: String,
    pub source_revision: Option<String>,
    pub channel: Option<String>,
    pub target: String,
    pub api_version: String,
    pub descriptor_sha256: String,
    pub methods: Vec<String>,
    pub limits: BackendLimits,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackendLimits {
    pub max_request_bytes: String,
    pub max_response_bytes: String,
    pub max_content_bytes: Option<String>,
    pub max_evidence_bytes: Option<String>,
    pub max_chunk_bytes: Option<u32>,
    pub max_page_items: Option<u32>,
    pub max_stream_buffer_items: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AdmissionIssue {
    pub path: String,
    pub message: String,
    pub expected: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RegistryCause {
    pub message: String,
    pub cause: Option<Box<RegistryCause>>,
}

/* === Enums === */

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum ConnectionTarget {
    Local {
        endpoint: String,
        /// The Per-Launch Bearer of the Desktop's Own Host; Never Leaves the Native Process.
        #[serde(skip)]
        credential: Option<LocalCredential>,
    },
    Remote {
        pairing_file: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionPhase {
    Disconnected,
    Connecting,
    Connected,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConnectionError {
    Registry { message: String, cause: Option<Box<RegistryCause>> },
    InvalidTarget { message: String },
    AuthenticationRequired,
    Unauthenticated,
    PermissionDenied,
    Transport { cause: String },
    IncompatibleApi,
    IdentityChanged,
    BackendUnavailable { cause: String },
    ExecutionRejected { code: String, message: String, issues: Vec<AdmissionIssue> },
    WaitTimedOut,
    Superseded,
    NotConnected,
    GenerationExhausted,
}

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
