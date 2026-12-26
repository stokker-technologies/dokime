/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Reconcile Installation Plugin Bundles and the Organization Appearance

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    env, io,
    path::{Path, PathBuf},
};

// Third Party Imports
use prost::Message;

// Local Imports
use super::Host;
use dokime_packaging::{installation, organization};
use dokime_protocol::host::{AppearanceLogo, AppearanceSnapshot, LogoVariant, OrganizationIdentity};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Host {
    /// The Installed Organization Pack's Appearance; Without a Loadable Pack the Host Keeps the Default.
    pub(crate) fn installed_appearance(&self, message_bytes: usize) -> AppearanceSnapshot {
        let default = || AppearanceSnapshot {
            app_name: "Dokime".into(),
            ..Default::default()
        };
        let pack = match self.installation_directory() {
            Ok(directory) => organization::installed(&directory),
            Err(error) => {
                tracing::error!(%error, "Load Organization Pack: Run the Host From Its Installation Folder");
                return default();
            }
        };
        let Some(pack) = pack else { return default() };
        let loaded = organization::read(&pack).and_then(|resolved| resolved.appearance()).map(snapshot).and_then(|snapshot| {
            if snapshot.encoded_len() > message_bytes {
                return Err(format!("its appearance exceeds the {message_bytes}-byte message budget"));
            }
            Ok(snapshot)
        });
        loaded.unwrap_or_else(|error| {
            let message = format!("Load Organization Pack {}: {error}; Correct the Pack and Restart the Host", pack.display());
            tracing::error!(pack = %pack.display(), %message, "Organization Pack Not Applied");
            default()
        })
    }

    // The Configured Installation Folder, Else the Folder Beside the Running Product Executable.
    pub(super) fn installation_directory(&self) -> io::Result<PathBuf> {
        match &self.settings.installation {
            Some(directory) => Ok(directory.clone()),
            None => env::current_exe().and_then(|executable| installation::directory(&executable).map(Path::to_path_buf)),
        }
    }
}

/* === Public Functions === */

/* === Private Functions === */

// The Pack's Identity, Inline Logos and Self-Contained Stylesheet, Absent When the Pack Has No Theme.
fn snapshot(appearance: organization::Appearance) -> AppearanceSnapshot {
    let logos = appearance.logos.into_iter().map(|(variant, data_uri)| {
        let variant = match variant.as_str() {
            "transparent_on_light" => LogoVariant::TransparentOnLight,
            "transparent_on_dark" => LogoVariant::TransparentOnDark,
            "contained_on_light" => LogoVariant::ContainedOnLight,
            "contained_on_dark" => LogoVariant::ContainedOnDark,
            _ => LogoVariant::Unspecified,
        };
        AppearanceLogo { variant: variant as i32, data_uri }
    });
    AppearanceSnapshot {
        organization: appearance.organization.map(|organization| OrganizationIdentity {
            name: organization.name,
            unit: organization.unit,
            website: organization.website,
        }),
        title_template: Some(appearance.title_template),
        logos: logos.collect(),
        stylesheet: (!appearance.css.is_empty()).then_some(appearance.css),
        app_name: appearance.label,
    }
}

/* === Tests === */
