/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// SystemConfiguration's Dynamic Store: the Live Network State configd Publishes

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use system_configuration::core_foundation::array::CFArray;
use system_configuration::core_foundation::base::{CFType, TCFType};
use system_configuration::core_foundation::boolean::CFBoolean;
use system_configuration::core_foundation::dictionary::CFDictionary;
use system_configuration::core_foundation::string::CFString;
use system_configuration::dynamic_store::{SCDynamicStore, SCDynamicStoreBuilder};

// Local Imports

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// One Session With configd.
pub struct Store(SCDynamicStore);

/// One Dictionary Published Under a Key.
pub struct Entry(CFDictionary<CFString, CFType>);

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    pub fn open() -> Option<Self> {
        SCDynamicStoreBuilder::new("dokime").build().map(Self)
    }

    /// Every Key Matching the Regular Expression.
    pub fn keys(&self, pattern: &str) -> Vec<String> {
        self.0.get_keys(pattern).map(|keys| keys.iter().map(|key| key.to_string()).collect()).unwrap_or_default()
    }

    pub fn get(&self, key: &str) -> Option<Entry> {
        let dictionary = self.0.get(key)?.downcast_into::<CFDictionary>()?;
        // SAFETY: configd Publishes Property Lists, Whose Dictionaries Hold String Keys and Core Foundation Values.
        Some(Entry(unsafe { CFDictionary::wrap_under_get_rule(dictionary.as_concrete_TypeRef()) }))
    }

    /// The Interface Carrying the Default Route, IPv4 Before IPv6.
    pub fn primary_interface(&self) -> Option<String> {
        ["IPv4", "IPv6"].into_iter().find_map(|family| self.get(&format!("State:/Network/Global/{family}"))?.text("PrimaryInterface"))
    }

    /// Whether the Interface Has a Link; Absent for Interfaces That Report None, Such as Tunnels.
    pub fn link(&self, interface: &str) -> Option<bool> {
        self.get(&format!("State:/Network/Interface/{interface}/Link"))?.flag("Active")
    }
}

impl Entry {
    pub fn text(&self, key: &str) -> Option<String> {
        Some(self.value(key)?.downcast::<CFString>()?.to_string())
    }

    pub fn flag(&self, key: &str) -> Option<bool> {
        Some(self.value(key)?.downcast::<CFBoolean>()?.into())
    }

    pub fn texts(&self, key: &str) -> Vec<String> {
        let Some(values) = self.value(key).and_then(|value| value.downcast::<CFArray>()) else {
            return Vec::new();
        };
        values
            .iter()
            // SAFETY: A Property List Array Holds Core Foundation Values.
            .filter_map(|value| unsafe { CFType::wrap_under_get_rule(*value) }.downcast::<CFString>())
            .map(|value| value.to_string())
            .collect()
    }

    fn value(&self, key: &str) -> Option<CFType> {
        self.0.find(CFString::new(key)).map(|value| value.clone())
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
