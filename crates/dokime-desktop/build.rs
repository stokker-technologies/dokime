// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

fn main() {
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        use dokime_packaging::organization;
        use std::path::Path;

        let root = Path::new("../../assets/organization");
        println!("cargo:rerun-if-changed={}", root.display());
        let mut resources = tauri_winres::WindowsResource::new();
        if root.join("organization.toml").is_file() {
            let pack = organization::read(root).expect("Read the distribution organization");
            let appearance = pack.appearance().expect("Read the desktop appearance");
            resources.set("ProductName", &appearance.label);
            resources.set("FileDescription", &appearance.label);
            let path = Path::new(&std::env::var_os("OUT_DIR").unwrap()).join("application.ico");
            let icon = pack.application_image().expect("Read application artwork");
            organization::write_ico(&icon, &path).expect("Encode the desktop icon");
            resources.set_icon_with_id(path.to_str().unwrap(), &organization::APPLICATION_ICON_ID.to_string());
        }
        resources.compile().expect("Embed desktop resources");
    }
}
