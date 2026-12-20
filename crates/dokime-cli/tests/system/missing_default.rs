/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Check a Plugin Before Shipping It

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{env, error::Error, fs, path::PathBuf};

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

#[test]
fn plugin_check_refuses_a_missing_default() -> Result<(), Box<dyn Error>> {
    super::credentials::run(Box::pin(async {
        let project = super::credentials::tempdir()?;
        let fixture = super::root().join("sdk/tests/fixtures/python/inputs");
        for file in ["dokime.toml", "plugin.py"] {
            fs::copy(fixture.join(file), project.path().join(file))?;
        }
        let python = env::var_os("DOKIME_PYTHON")
            .map(PathBuf::from)
            .unwrap_or_else(|| super::root().join(if cfg!(windows) { ".venv/Scripts/python.exe" } else { ".venv/bin/python" }));
        let path = env::join_paths(
            std::iter::once(python.parent().unwrap().to_owned()).chain(env::split_paths(&env::var_os("PATH").unwrap_or_default())),
        )?;
        let output = super::command().env("PATH", path).args(["plugin", "check"]).arg(project.path()).output().await?;
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success() && error.contains("project") && error.contains("assets/project.xml"), "{error}");
        Ok(())
    }))
}
