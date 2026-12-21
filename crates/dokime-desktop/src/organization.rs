// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use dokime_packaging::{
    installation,
    organization::{self, Appearance, policy::UpdatePolicy},
};
use dokime_runtime::policy::Policy;
use std::{
    path::Path,
    sync::{Arc, OnceLock},
};

struct Installed {
    appearance: Appearance,
    icon: Option<Arc<image::RgbaImage>>,
    updates: Option<UpdatePolicy>,
}

fn load(exe: &Path) -> Result<Option<Installed>, String> {
    let root = installation::directory(exe).map_err(|error| error.to_string())?;
    let Some(directory) = organization::installed(root) else { return Ok(None) };
    let pack = organization::read(&directory)?;
    let appearance = pack.appearance()?;
    let updates = pack
        .manifest
        .get("updates")
        .cloned()
        .map(|value| value.try_into().map_err(|_| "Invalid organization update settings"))
        .transpose()?;
    // Only GPUI's X11 backend consumes WindowOptions.icon.
    let icon = if cfg!(any(target_os = "linux", target_os = "freebsd", test)) && pack.asset("application").is_some() {
        Some(Arc::new(pack.application_image()?.thumbnail(128, 128).into_rgba8()))
    } else {
        None
    };
    Ok(Some(Installed { appearance, icon, updates }))
}

fn installed() -> Result<Option<&'static Installed>, String> {
    static PACK: OnceLock<Result<Option<Installed>, String>> = OnceLock::new();
    PACK.get_or_init(|| {
        std::env::current_exe()
            .map_err(|error| error.to_string())
            .and_then(|exe| load(&exe))
            .inspect_err(|error| tracing::error!(%error, "the installed organization could not be loaded"))
    })
    .as_ref()
    .map(Option::as_ref)
    .map_err(Clone::clone)
}

pub(crate) fn installed_appearance() -> Option<Appearance> {
    installed().ok().flatten().map(|pack| pack.appearance.clone())
}

pub(crate) fn window_icon() -> Option<Arc<image::RgbaImage>> {
    installed().ok().flatten()?.icon.clone()
}

pub(crate) fn installed_updates() -> Result<Option<UpdatePolicy>, String> {
    Ok(installed()?.and_then(|pack| pack.updates.clone()))
}

pub(crate) fn plugin_installs_allowed() -> bool {
    allows_installs(Policy::read())
}

fn allows_installs(policy: dokime_runtime::Result<Policy>) -> bool {
    policy.is_ok_and(|policy| policy.allows_plugin_install())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn unreadable_or_disabled_policy_refuses_installs() {
        assert!(allows_installs(Ok(Policy::default())));
        assert!(!allows_installs(Ok(Policy {
            plugin_install: Some(false),
            ..Policy::default()
        })));
        assert!(!allows_installs(Err(dokime_runtime::Error::Invalid("unreadable".into()))));
    }

    #[test]
    fn only_the_executables_own_pack_supplies_appearance_and_updates() {
        let root = tempfile::tempdir().unwrap();
        let exe = root.path().join("bin/desktop");
        let pack = exe.parent().unwrap().join(installation::ORGANIZATION);
        fs::create_dir_all(&pack).unwrap();
        assert!(load(&exe).unwrap().is_none());
        fs::create_dir(pack.join("icons")).unwrap();
        let pixel = image::Rgba([1u8, 2, 3, 255]);
        image::RgbaImage::from_pixel(2, 2, pixel).save(pack.join("icons/icon.png")).unwrap();
        fs::write(
            pack.join("organization.toml"),
            "[app]\nlabel='Lunar Bench'\n[app.artwork]\napplication='icons/icon.png'\n[updates]\nmode='disabled'",
        )
        .unwrap();
        let loaded = load(&exe).unwrap().unwrap();
        assert_eq!(loaded.appearance.label, "Lunar Bench");
        assert_eq!(*loaded.icon.unwrap().get_pixel(0, 0), pixel);
        assert_eq!(loaded.updates.unwrap().mode, organization::policy::Mode::Disabled);
        assert!(load(&root.path().join("desktop")).unwrap().is_none());
    }

    #[test]
    fn a_broken_pack_is_an_error_for_update_policy() {
        let root = tempfile::tempdir().unwrap();
        let pack = root.path().join(installation::ORGANIZATION);
        fs::create_dir(&pack).unwrap();
        for text in ["[app", "[app]\nlabel='Lunar Bench'\ntitle_template=42", "[app]\nlabel='Lunar Bench'\n[updates]\nmode='bad'"] {
            fs::write(pack.join("organization.toml"), text).unwrap();
            assert!(load(&root.path().join("desktop")).is_err());
        }
    }
}
