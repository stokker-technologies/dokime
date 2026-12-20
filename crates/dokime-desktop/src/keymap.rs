// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Keybindings from TOML, the Kastalia model: the shipped defaults, then the user's overrides in
//! `user.toml` beside them. Commands are named in the files; [`crate::route::commands`] maps each
//! name to what it runs.

use crate::route::commands;
use gpui_kit::{App, Global, KeyBinding};
use std::{collections::BTreeMap, path::Path};

/// The shipped bindings.
pub const DEFAULT: &str = include_str!("../keybindings/default.toml");

const USER: &str = "# Your keybindings. A binding here replaces the same keys in default.toml, and \"\" turns one\n# off. Copy a table header and a line from default.toml to start, for example:\n#\n# [Global]\n# \"secondary-shift-p\" = \"Search\"\n";

/// Bindings by context, then keys, to command names.
type Table = BTreeMap<String, BTreeMap<String, String>>;

/// The keys bound to each command name, for menus, the palette and the shortcuts sheet.
#[derive(Default)]
pub struct Shortcuts(pub Vec<(String, &'static str)>);

impl Global for Shortcuts {}

impl Shortcuts {
    /// The keys bound to `name`, in file order.
    pub fn keys<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'static str> + 'a {
        self.0.iter().filter(move |(command, _)| !name.is_empty() && command == name).map(|(_, keys)| *keys)
    }
}

/// Binds the default keybindings and, with a `folder`, writes `default.toml` there for reference and
/// lays `user.toml` over it.
pub fn bind(folder: Option<&Path>, cx: &mut App) {
    let mut problems = Vec::new();
    let mut table: Table = toml::from_str(DEFAULT).expect("the shipped keybindings parse");
    if let Some(folder) = folder {
        if let Err(error) = write_files(folder) {
            problems.push(format!("Cannot write the keybindings folder: {error}"));
        }
        match std::fs::read_to_string(folder.join("user.toml")).map(|text| toml::from_str::<Table>(&text)) {
            Ok(Ok(user)) => merge(&mut table, user),
            Ok(Err(error)) => problems.push(format!("user.toml is not valid TOML: {error}")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => problems.push(format!("Cannot read user.toml: {error}")),
        }
    }
    let mut bindings = Vec::new();
    let mut shown = Vec::new();
    for (context, keys) in &table {
        if context != "Global" {
            problems.push(format!("Unknown keybinding context {context:?}"));
            continue;
        }
        for (keystrokes, name) in keys {
            let Some(entry) = commands().find(|entry| !entry.name.is_empty() && entry.name == name) else {
                problems.push(format!("Unknown command {name:?} for {keystrokes}"));
                continue;
            };
            let keys = keystrokes.replace("secondary", if cfg!(target_os = "macos") { "cmd" } else { "ctrl" });
            match KeyBinding::load(&keys, Box::new(entry.command), None, false, None, cx) {
                Ok(binding) => {
                    bindings.push(binding);
                    // Leaked once per binding at start, so key labels can be drawn without parsing each frame.
                    shown.push((name.clone(), &*Box::leak(keys.into_boxed_str())));
                }
                Err(_) => problems.push(format!("Cannot read the keys {keystrokes:?}")),
            }
        }
    }
    cx.bind_keys(bindings);
    for problem in &problems {
        tracing::warn!(%problem, "keybindings");
    }
    cx.set_global(Shortcuts(shown));
}

/// Lays `user` over `table`: the same keys in the same context are replaced, and `""` removes them.
fn merge(table: &mut Table, user: Table) {
    for (context, keys) in user {
        let target = table.entry(context).or_default();
        for (keystrokes, command) in keys {
            if command.is_empty() {
                target.remove(&keystrokes);
            } else {
                target.insert(keystrokes, command);
            }
        }
    }
}

fn write_files(folder: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let default = folder.join("default.toml");
    if std::fs::read_to_string(&default).ok().as_deref() != Some(DEFAULT) {
        std::fs::write(default, DEFAULT)?;
    }
    let user = folder.join("user.toml");
    if !user.exists() {
        std::fs::write(user, USER)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_default_names_a_command() {
        let table: Table = toml::from_str(DEFAULT).unwrap();
        for name in table["Global"].values() {
            assert!(commands().any(|e| e.name == name), "{name} names no command");
        }
        assert_eq!(table["Global"]["secondary-shift-p"], "OpenCommandPalette");
    }

    #[test]
    fn platform_keys_override_equivalent_sequences() {
        let modifier = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
        let mut table: Table = toml::from_str("[Global]\n'secondary-k' = 'Search'\n'secondary-k secondary-shift-p' = 'Quit'").unwrap();
        let user = format!("[Global]\n'{modifier}-k' = 'GoBack'\n'{modifier}-k shift-{modifier}-p' = ''");
        merge(&mut table, toml::from_str(&user).unwrap());
        assert_eq!(table["Global"].len(), 1);
        assert_eq!(table["Global"][&format!("{modifier}-k")], "GoBack");
    }

    #[test]
    fn user_bindings_replace_and_remove_defaults() {
        let mut table: Table = toml::from_str(DEFAULT).unwrap();
        merge(&mut table, toml::from_str("[Global]\n\"secondary-q\" = \"\"\n\"secondary-=\" = \"DecreaseTextSize\"\n").unwrap());
        assert!(!table["Global"].contains_key("secondary-q"), "an empty command turns a binding off");
        assert_eq!(table["Global"]["secondary-="], "DecreaseTextSize");
        assert_eq!(table["Global"]["secondary-b"], "ToggleSidebar", "other bindings stay");
    }
}
