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

// Local Imports
use super::ConnectionError;
use harmos_runtime::failure::Report;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl From<super::host::Error> for ConnectionError {
    fn from(error: super::host::Error) -> Self {
        use super::host::Error;
        match error {
            Error::Target(message) => Self::InvalidTarget { message },
            Error::Rpc(status) => rpc_error(status),
            Error::IdentityChanged => Self::IdentityChanged,
            Error::IncompleteIdentity => Self::IncompatibleApi,
            Error::Superseded => Self::Superseded,
            Error::Disconnected => Self::NotConnected,
            Error::Transport(error) => Self::Transport { cause: Report(&error).to_string() },
            Error::Host(error) => Self::BackendUnavailable { cause: Report(&error).to_string() },
        }
    }
}

/* === Public Functions === */

pub(super) fn rpc_error(status: tonic::Status) -> ConnectionError {
    match status.code() {
        tonic::Code::Unauthenticated => ConnectionError::Unauthenticated,
        tonic::Code::PermissionDenied => ConnectionError::PermissionDenied,
        _ => ConnectionError::BackendUnavailable {
            cause: crate::client::reason(&status).into(),
        },
    }
}

/* === Private Functions === */

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_refusal_keeps_the_hosts_own_reason() {
        let refused = ConnectionError::from(super::super::host::Error::Rpc(tonic::Status::failed_precondition("Open Store: Disk Full")));
        assert_eq!(refused, ConnectionError::BackendUnavailable { cause: "Open Store: Disk Full".into() });
        assert_eq!(rpc_error(tonic::Status::unauthenticated("Pair Again")), ConnectionError::Unauthenticated);
    }
}
