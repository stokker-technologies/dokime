/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Disposable Credential Folders for Host Stories

/* === Modules === */

/* === Re-Exports === */

pub use tempfile::{TempDir as Root, tempdir};

/* === Imports === */

// Standard Library Imports
use std::{path::Path, sync::OnceLock};

// Third Party Imports

// Local Imports
use dokime_runtime::CredentialNamespace;

/* === Constants === */

static ROOT: OnceLock<Root> = OnceLock::new();

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub fn under(root: &Path) -> CredentialNamespace {
    CredentialNamespace::new(format!("file:{}", root.join("credentials").display())).unwrap()
}

pub fn namespace() -> CredentialNamespace {
    if let Ok(value) = std::env::var("DOKIME_CREDENTIAL_NAMESPACE")
        && value.starts_with("file:")
    {
        return CredentialNamespace::new(value).unwrap();
    }
    under(
        ROOT.get_or_init(|| {
            let root = tempdir().unwrap();
            // Static TempDirs have no destructor at process exit.
            assert_eq!(unsafe { libc::atexit(cleanup) }, 0);
            root
        })
        .path(),
    )
}

/// Run a Story on Worker Threads, as Hosts Do, So Synchronous Storage Reads Can Wait Off a Worker.
pub fn run<T>(story: std::pin::Pin<Box<impl std::future::Future<Output = T>>>) -> T {
    run_on(tokio::runtime::Builder::new_multi_thread(), story)
}

/// Run a Story on One Thread, for Stories That Pause Tokio's Clock; They Must Not Read Samples.
pub fn run_paused<T>(story: std::pin::Pin<Box<impl std::future::Future<Output = T>>>) -> T {
    run_on(tokio::runtime::Builder::new_current_thread(), story)
}

fn run_on<T>(mut builder: tokio::runtime::Builder, story: std::pin::Pin<Box<impl std::future::Future<Output = T>>>) -> T {
    builder.enable_all().build().unwrap().block_on(story)
}

/* === Private Functions === */

#[ctor::ctor(unsafe)]
fn guard() {
    dokime_runtime::credentials::require_file_credentials();
}

extern "C" fn cleanup() {
    if let Some(root) = ROOT.get() {
        let _ = std::fs::remove_dir_all(root.path());
    }
}

/* === Tests === */
