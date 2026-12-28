/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Resolve Installation Resources

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    io,
    path::{Path, PathBuf},
};

// Third Party Imports

// Local Imports

/* === Constants === */

pub const ORGANIZATION: &str = "organization";
pub const PLUGINS: &str = "plugins";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Resolve Resources Beside the Installed Product Executable, Including Linux's Real Binary, or in the macOS Application's Resources.
pub fn directory(executable: &Path) -> io::Result<PathBuf> {
    // A Command-Line Link on PATH Leads Into the Application Bundle.
    let linked = if cfg!(target_os = "macos") { executable.canonicalize().ok() } else { None };
    let folder = linked.as_deref().unwrap_or(executable).parent();
    let folder = folder.ok_or_else(|| io::Error::other("Resolve Installation: Use a Product Executable With a Parent Folder"))?;
    match folder.parent() {
        Some(contents) if folder.ends_with("Contents/MacOS") => Ok(contents.join("Resources")),
        _ => Ok(folder.to_owned()),
    }
}

/* === Private Functions === */

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resources_sit_beside_the_executable_or_in_the_application_bundle() {
        let resolve = |executable: &str| directory(Path::new(executable)).unwrap();
        assert_eq!(resolve("absent/lib/dokime/dokime-gui"), Path::new("absent/lib/dokime"));
        assert_eq!(resolve("absent/Dokime.app/Contents/MacOS/dokime-gui"), Path::new("absent/Dokime.app/Contents/Resources"));
    }
}
