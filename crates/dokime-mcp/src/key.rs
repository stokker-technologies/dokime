/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// The Key Assistants Present

/* === Imports === */

// Standard Library Imports
use std::{
    fmt,
    fs::OpenOptions,
    io::{self, Write},
    path::Path,
    sync::Arc,
};

// Third Party Imports
use sha2::{Digest, Sha256};

/* === Constants === */

const KEY_BYTES: usize = 32;

/* === Structs === */

/// A bearer key kept in a file only this user can read, so a client's saved setup keeps working across restarts.
#[derive(Clone)]
pub struct Key(Arc<str>);

/* === Implementations === */

impl Key {
    /// Reads the key at `path`, or creates it the first time.
    pub fn load(path: &Path) -> io::Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) if text.trim().len() == KEY_BYTES * 2 => return Ok(Self(text.trim().into())),
            Ok(_) => return Err(io::Error::other(format!("Remove {} to create a new key", path.display()))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let mut bytes = [0u8; KEY_BYTES];
        getrandom::fill(&mut bytes).map_err(io::Error::other)?;
        let key = bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        let mut options = OpenOptions::new();
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.create_new(true).write(true).open(path)?.write_all(key.as_bytes())?;
        Ok(Self(key.into()))
    }

    /// The `authorization` header value a client sends.
    pub fn authorization(&self) -> String {
        format!("Bearer {}", self.0)
    }

    pub(crate) fn admits(&self, authorization: Option<&[u8]>) -> bool {
        // Digests Differ Everywhere When the Keys Differ Anywhere, So Timing Reveals Nothing About the Key
        Sha256::digest(authorization.unwrap_or_default()) == Sha256::digest(self.authorization())
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Key(..)")
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::Key;

    #[test]
    fn a_key_survives_restarts_and_admits_only_itself() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("mcp.key");
        let key = Key::load(&path).unwrap();
        assert_eq!(Key::load(&path).unwrap().authorization(), key.authorization());
        assert!(key.admits(Some(key.authorization().as_bytes())));
        assert!(!key.admits(None) && !key.admits(Some(b"Bearer ")));
        assert_eq!(format!("{key:?}"), "Key(..)");
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);
        std::fs::write(&path, "short").unwrap();
        assert!(Key::load(&path).is_err());
    }
}
