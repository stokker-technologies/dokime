/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Microsoft Fabric Plugin Integration Tests: the Shared Store Against an In-Process OneLake

/* === Modules === */

mod onelake;
mod signin;

/* === Re-Exports === */

/* === Imports === */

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
fn the_plugin_declares_its_settings_sign_in_and_shared_store() -> dokime::Result<()> {
    let plugin = plugin_fabric::plugin()?;
    let settings = plugin.settings.iter().map(|setting| setting.identifier.as_str()).collect::<Vec<_>>();
    assert_eq!(settings, ["store_url", "tables_url", "model_name", "tenant", "client_id", "authority", "fabric_api"]);
    assert!(plugin.secrets.iter().all(|secret| !secret.required), "a tester signs in or a lab machine saves its secret, not both");
    let store = plugin.store.as_ref().expect("the plugin offers a shared store");
    assert_eq!(store.label, "Microsoft Fabric");
    assert!(store.tables.is_some(), "the store publishes Power BI tables");
    let page = plugin.page.as_ref().expect("the plugin composes its own settings page");
    let sections = page.sections.iter().map(|section| section.label.as_str()).collect::<Vec<_>>();
    assert_eq!(sections, ["Shared Store", "Power BI", "Microsoft Account"]);
    let named = page.sections.iter().flat_map(|section| &section.settings).collect::<Vec<_>>();
    assert_eq!(named, settings, "every setting appears on the page once");
    assert!(page.sections[1].status.is_some(), "the Power BI section says how the model's publication went");
    assert!(page.sections[2].status.is_some(), "the account section says who is signed in");
    plugin_fabric::declarations()?;
    Ok(())
}
