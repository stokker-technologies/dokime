/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Own Disposable Desktop Story Roots

/* === Modules === */

/* === Re-Exports === */

pub use tempfile::TempDir as Root;

/* === Imports === */

// Standard Library Imports
use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

// Third Party Imports
use futures_util::FutureExt;

// Local Imports

/* === Constants === */

/* === Macros === */

tokio::task_local! {
    static STORY: PathBuf;
    static OWNERS: Arc<Mutex<Vec<crate::native_session::DesktopSession>>>;
}

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub fn fixture(name: &str) -> PathBuf {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let profile = std::env::var("TEST_PROFILE").unwrap_or_else(|_| "dev".into());
    let target = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    repository.join("target/build").join(profile).join(target).join("fixtures/host").join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

/// Stop Desktop Hosts Even When a Story Panics.
pub fn run<T>(story: impl Future<Output = T>) -> T {
    let root = tempfile::tempdir().unwrap();
    let owners = Arc::new(Mutex::new(Vec::new()));
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let result = runtime.block_on(STORY.scope(
        root.path().to_owned(),
        OWNERS.scope(owners.clone(), async {
            let result = std::panic::AssertUnwindSafe(story).catch_unwind().await;
            let retained = std::mem::take(&mut *owners.lock().unwrap());
            for owner in retained {
                if let Err(error) = owner.shutdown().await {
                    eprintln!("Stop Desktop Story Host: {error:?}");
                }
            }
            result
        }),
    ));
    drop(runtime);

    match result {
        Ok(value) => value,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

pub fn credentials() -> dokime_runtime::CredentialNamespace {
    STORY.try_with(|root| dokime_test_support::credentials::under(root)).unwrap_or_else(|_| dokime_test_support::credentials::namespace())
}

pub fn tempdir() -> std::io::Result<Root> {
    STORY.with(|root| tempfile::tempdir_in(root))
}

pub fn register(owner: crate::native_session::DesktopSession) {
    let _ = OWNERS.try_with(|owners| owners.lock().unwrap().push(owner));
}

/* === Private Functions === */

/* === Tests === */
