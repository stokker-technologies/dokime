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
    let settings = plugin.settings.iter().map(|setting| setting.name.as_str()).collect::<Vec<_>>();
    assert_eq!(settings, ["store_url", "tenant", "client_id", "authority"]);
    assert!(plugin.secrets.iter().all(|secret| !secret.required), "a tester signs in or a lab machine saves its secret, not both");
    assert_eq!(plugin.store.as_ref().map(|store| store.label.as_str()), Some("Microsoft Fabric"));
    plugin_fabric::declarations()?;
    Ok(())
}
