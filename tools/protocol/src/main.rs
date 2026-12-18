/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Generate the Checked-In Protocol Bindings.

/* === Modules === */

mod protocol;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::error::Error;
use std::fs;
use std::path::Path;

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

fn main() -> Result<(), Box<dyn Error>> {
    // `--check` Compares Instead of Writing, So CI Proves the Checked-In Crate Matches Its Contracts.
    let check = std::env::args().skip(1).any(|argument| argument == "--check");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = tempfile::tempdir()?;
    protocol::generate(&root, output.path())?;
    let generated_root = root.join("crates/dokime-protocol/src/generated");
    fs::create_dir_all(&generated_root)?;
    let mut differences = Vec::new();
    // Remove Outputs Whose Contract Package Was Deleted.
    for entry in fs::read_dir(&generated_root)? {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == "rs") && !output.path().join(path.file_name().unwrap()).is_file() {
            if check {
                differences.push(format!("Obsolete: {}", path.display()));
            } else {
                fs::remove_file(path)?;
            }
        }
    }
    for entry in fs::read_dir(output.path())? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_str().ok_or("Generated Filename Is Not UTF-8")?;
        if name.starts_with("harmos.") {
            continue;
        }
        let destination = match name {
            "descriptors.bin" | "reflection.rs" | "sources.rs" => root.join("crates/dokime-protocol/src").join(name),
            _ => generated_root.join(name),
        };
        let bytes = fs::read(entry.path())?;
        if fs::read(&destination).ok().as_deref() != Some(bytes.as_slice()) {
            if check {
                differences.push(format!("Changed: {}", destination.display()));
            } else {
                fs::write(destination, bytes)?;
            }
        }
    }
    if !differences.is_empty() {
        return Err(format!("Check Protocol Crate: Run mise run generate\n{}", differences.join("\n")).into());
    }
    Ok(())
}

/* === Tests === */
