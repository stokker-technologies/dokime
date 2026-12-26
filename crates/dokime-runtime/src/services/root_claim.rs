/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Bind a Root's Credential Identity to the One Folder That Owns It

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::path::{Path, PathBuf};

// Third Party Imports

// Local Imports
use crate::{Error, Result};
use dokime_operations::host::credentials::{CredentialNamespace, Entry};
use dokime_storage::settings::Settings;

/* === Constants === */

// One native entry per backend identity names the folder that owns its credential accounts.
const OWNER: &str = "root";
// The Slot Journals Leave With the Earlier Credential-Slot Migration (host/earlier.rs).
const CREDENTIAL_RECORDS: [&str; 4] = ["secrets", "secret-key-slots", "access", "access-key-slots"];

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

enum Owner {
    This,
    Copied(PathBuf),
    Unclaimed,
}

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub fn credential_namespace(root: &Path, configured: &CredentialNamespace) -> Result<CredentialNamespace> {
    configured.resolve(root, crate::paths::ApplicationPaths::installed_data, cfg!(debug_assertions)).map_err(Error::Invalid)
}

/// Claims the backend identity for this folder at open, refusing a copied folder that holds credential records.
///
/// A folder copy carries `backend-id` and the credential catalogs, but not the native owner entry, so the
/// original folder stays the only one that may read, rotate or remove those accounts. A moved root reclaims.
pub(crate) fn claim(root: &Path, identity: &str, settings: &Settings, namespace: &CredentialNamespace, require_claim: bool) -> Result<()> {
    match owner(root, identity, namespace)? {
        Owner::This => Ok(()),
        Owner::Copied(original) if holds_credentials(settings)? => Err(copied("Open Evidence Root", root, &original)),
        Owner::Copied(_) => Ok(()),
        Owner::Unclaimed if require_claim => Err(Error::Invalid(format!(
            "Open {}: No local credential for this existing root. Set DOKIME_CREDENTIAL_NAMESPACE to the original namespace \
             (DOKIME_CREDENTIAL_NAMESPACE=dokime for the default store) or choose a fresh folder.",
            root.display()
        ))),
        Owner::Unclaimed => entry(identity, namespace)?.set_password(&canonical(root)?).map_err(unavailable),
    }
}

/// Checks that this folder owns the credentials it is about to remove.
pub(crate) fn require_owner(root: &Path, identity: &str, settings: &Settings, namespace: &CredentialNamespace) -> Result<()> {
    if !holds_credentials(settings)? {
        return Ok(());
    }
    match owner(root, identity, namespace)? {
        Owner::This => Ok(()),
        Owner::Copied(original) => Err(copied("Remove Credentials", root, &original)),
        Owner::Unclaimed => Err(Error::Invalid(format!(
            "Remove Credentials: Open {} With the Host Once So It Claims Its Credentials, Then Retry",
            root.display()
        ))),
    }
}

/// Releases the claim after this folder's credentials are removed.
pub(crate) fn release(root: &Path, host_id: &str, namespace: &CredentialNamespace) -> Result<()> {
    if let Owner::This = owner(root, host_id, namespace)? {
        entry(host_id, namespace)?.delete_credential().map_err(unavailable)?;
    }
    Ok(())
}

/// Forgets credential records in a diagnostic copy without touching any native account.
pub fn detach_credentials(copy: &Path) -> Result<()> {
    let settings = Settings::open(copy)?;
    for record in CREDENTIAL_RECORDS {
        settings.delete(record)?;
    }
    Ok(())
}

/* === Private Functions === */

fn owner(root: &Path, host_id: &str, namespace: &CredentialNamespace) -> Result<Owner> {
    let path = canonical(root)?;
    let claimed = match entry(host_id, namespace)?.get_password() {
        Ok(claimed) => claimed,
        Err(keyring::Error::NoEntry) => return Ok(Owner::Unclaimed),
        Err(error) => return Err(unavailable(error)),
    };
    if claimed == path {
        return Ok(Owner::This);
    }
    // The Claimed Folder Still Holds the Same Identity: This Folder Is Its Copy.
    let original = PathBuf::from(&claimed);
    if std::fs::read_to_string(original.join("backend-id")).is_ok_and(|identity| identity == host_id) {
        return Ok(Owner::Copied(original));
    }
    Ok(Owner::Unclaimed)
}

fn holds_credentials(settings: &Settings) -> Result<bool> {
    for record in CREDENTIAL_RECORDS {
        if settings.contains(record)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn canonical(root: &Path) -> Result<String> {
    let path = std::fs::canonicalize(root).map_err(|source| Error::RootIo { path: root.to_owned(), source })?;
    Ok(path.to_string_lossy().into_owned())
}

fn entry(host_id: &str, namespace: &CredentialNamespace) -> Result<Entry> {
    Entry::new(&namespace.service(OWNER), host_id).map_err(unavailable)
}

fn copied(action: &str, root: &Path, original: &Path) -> Error {
    Error::Invalid(format!(
        "{action}: {} Is a Copy of the Root at {}; Use That Root, or Copy Evidence Into a Fresh Root",
        root.display(),
        original.display()
    ))
}

fn unavailable(error: keyring::Error) -> Error {
    let action = if cfg!(target_os = "linux") {
        "Install or Unlock a Secret Service Such as GNOME Keyring and Retry"
    } else {
        "Unlock the Credential Store and Retry"
    };
    Error::Invalid(format!("Claim Root Credentials: {action}: {error}"))
}

/* === Tests === */
