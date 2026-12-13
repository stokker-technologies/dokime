/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// A Plugin's Own Settings Page: Its Status Line and Buttons, and the Secrets It Saves Itself

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::error::Error;
use std::time::Duration;

// Third Party Imports

// Local Imports
use dokime_runtime::{Host, PluginProcess};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/// The Page's Status Line Once It Reads `summary`.
async fn status(host: &Host, entry: &str, summary: &str) -> Result<bool, Box<dyn Error>> {
    for _ in 0..100 {
        let page = host.plugin_page(entry).await?;
        match page.statuses.first() {
            Some(status) if status.summary == summary => return Ok(status.attention),
            _ => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
    Err(format!("the page never read {summary:?}").into())
}

/* === Tests === */

#[test]
fn a_plugin_page_reports_status_and_its_buttons_save_declared_secrets() -> Result<(), Box<dyn Error>> {
    super::support::run(Box::pin(async {
        tokio::time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            let root = super::support::tempdir()?;
            let settings = super::support::settings();
            let host = Host::open(root.path(), settings.clone(), super::support::service_settings()).await?;
            let environment = [("DOKIME_PAGE_FIXTURE".to_owned(), "1".to_owned())];
            let mut plugin =
                PluginProcess::start_with_environment(&super::support::ping_fixture()?, true, &settings.placement, &environment).await?;
            let entry = host.add_remote("paged", plugin.endpoint()).await?;

            // The Page Names Its Sections and Asks the Tester to Sign In
            assert!(status(&host, &entry, "Not signed in").await?, "a missing sign-in asks for attention");
            let page = host.plugin_page(&entry).await?.page.expect("the fixture composes a page");
            let section = &page.sections[0];
            assert_eq!(section.metadata.as_ref().map(|metadata| metadata.label.as_str()), Some("Account"));
            assert_eq!(section.secrets, ["example.token"]);
            let actions = section.actions.iter().map(|action| action.metadata.clone().unwrap_or_default().identifier).collect::<Vec<_>>();
            assert_eq!(actions.len(), 2);

            // Signing In Saves the Plugin's Own Secret and Its Status Line Follows
            let reply = host.act_on_plugin_page(&entry, &actions[0]).await?.reply.unwrap_or_default();
            assert_eq!(reply.open_url, "https://example.com/sign-in");
            assert!(!status(&host, &entry, "Signed in as tester").await?);

            // Only a Button on the Page Runs; Signing Out Removes the Secret Again
            assert!(host.act_on_plugin_page(&entry, "example.ping").await.is_err());
            host.act_on_plugin_page(&entry, &actions[1]).await?;
            assert!(status(&host, &entry, "Not signed in").await?);

            host.shutdown().await?;
            plugin.close().await?;
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}
