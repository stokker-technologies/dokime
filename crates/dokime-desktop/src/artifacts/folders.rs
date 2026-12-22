// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Folders of an open execution's files: making one, and moving files and folders between them.
//!
//! A folder is only the leading part of its files' names, so an empty one lives here until a file lands in it.

use super::*;
use component::input::{Input, InputEvent, InputState};
use dokime_sdk::ArtifactState;
use std::collections::{BTreeSet, HashMap};

/// The folders made while the app runs, by execution, so leaving the page keeps the empty ones.
#[derive(Default)]
struct Made(HashMap<String, BTreeSet<String>>);
impl Global for Made {}

/// A row being dragged: a file by its artifact, or a folder.
#[derive(Clone)]
pub(super) struct Dragged {
    pub execution: Option<String>,
    pub path: String,
    pub file: Option<String>,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .gap_2()
            .px_2()
            .py_1()
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius)
            .child(if self.file.is_some() { IconName::File } else { IconName::Folder })
            .child(name(&self.path).to_owned())
    }
}

impl Dragged {
    /// Whether dropping this into `folder` of `execution` moves it: not where it already is, a folder into itself, nor
    /// into another execution.
    pub fn moves(&self, execution: &Option<String>, folder: &str) -> bool {
        self.execution == *execution && parent(&self.path) != folder && (self.file.is_some() || !within(folder, &self.path))
    }
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or_default()
}

pub(super) fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

pub(super) fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() { name.into() } else { format!("{folder}/{name}") }
}

/// Whether `path` is `folder` or lies in it.
fn within(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Whether a file or folder named `path` exists; a folder also exists by what it holds. Names differing only in
/// case count as the same, since an exported archive may be unpacked where they are.
fn taken(path: &str, files: &[ArtifactMetadata], made: &BTreeSet<String>) -> bool {
    let path = path.to_lowercase();
    files
        .iter()
        .map(|file| artifacts::display_path(&file.filename))
        .chain(made.iter().cloned())
        .any(|other| within(&other.to_lowercase(), &path))
}

/// The files to rename, and to what, when `dragged` is dropped into `folder`. A folder joins one already there with its
/// name, so dropping it again finishes a move that stopped halfway.
fn moves(dragged: &Dragged, folder: &str, files: &[ArtifactMetadata], made: &BTreeSet<String>) -> Result<Vec<(String, String)>, String> {
    let target = join(folder, name(&dragged.path));
    let place = if folder.is_empty() { "The top level" } else { folder };
    let mut held: BTreeSet<_> = files.iter().map(|file| artifacts::display_path(&file.filename).to_lowercase()).collect();
    if if dragged.file.is_some() { taken(&target, files, made) } else { held.contains(&target.to_lowercase()) } {
        return Err(format!("{place} already has an item with this name."));
    }
    files
        .iter()
        .map(|file| (file, artifacts::display_path(&file.filename)))
        .filter(|(file, path)| match &dragged.file {
            Some(id) => file.artifact_id == *id,
            None => within(path, &dragged.path),
        })
        .map(|(file, path)| {
            if file.state() == ArtifactState::Growing {
                return Err(format!("{path} is still being written. Move it once it is complete."));
            }
            let path = format!("{target}{}", &path[dragged.path.len()..]);
            if !held.insert(path.to_lowercase()) {
                return Err(format!("Two files would both be {path}. Move one of them somewhere else first."));
            }
            Ok((file.artifact_id.clone(), path))
        })
        .collect()
}

/// A new folder's path, or what is wrong with its name.
fn named(folder: &str, name: &str, files: &[ArtifactMetadata], made: &BTreeSet<String>) -> Result<String, &'static str> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Enter a name.");
    }
    let path = join(folder, name);
    if name.contains('/') || !dokime_runtime::is_relative_path(&path) {
        return Err("Use a name without / \\ : * ? \" < > or |, that does not end in a dot and that Windows does not reserve.");
    }
    if taken(&path, files, made) {
        return Err("An item with this name already exists here.");
    }
    Ok(path)
}

struct Form {
    owner: WeakEntity<Artifacts>,
    folder: String,
    name: Entity<InputState>,
    error: Option<&'static str>,
}

impl Form {
    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value();
        let folder = self.folder.clone();
        let Ok(result) = self.owner.update(cx, |this, cx| this.make(&folder, &name, cx)) else { return };
        match result {
            Ok(()) => window.close_dialog(cx),
            Err(error) => {
                self.error = Some(error);
                cx.notify()
            }
        }
    }
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let height = crate::settings_page::control_height(cx);
        v_flex()
            .gap_3()
            .child(crate::components::form_row("Name", Input::new(&self.name).id("folder-name").min_h(height)))
            .children(self.error.map(|error| div().text_sm().text_color(cx.theme().danger).child(error).test_text(error)))
            .child(
                h_flex().justify_end().child(
                    Button::new("create-folder")
                        .min_h(height)
                        .label("Create")
                        .primary()
                        .on_click(cx.listener(|this, _, window, cx| this.create(window, cx))),
                ),
            )
    }
}

impl Artifacts {
    pub(super) fn made(&self, cx: &App) -> BTreeSet<String> {
        let made = self.execution.as_ref().and_then(|id| cx.try_global::<Made>()?.0.get(id));
        made.cloned().unwrap_or_default()
    }

    fn change_made(&self, cx: &mut Context<Self>, change: impl FnOnce(&mut BTreeSet<String>)) {
        if let Some(id) = &self.execution {
            change(cx.default_global::<Made>().0.entry(id.clone()).or_default());
        }
        cx.notify()
    }

    /// The selected folder, which uploads and new folders go into, or the top level.
    pub(super) fn folder(&self, cx: &App) -> String {
        let selected = self.selected.as_deref().and_then(|key| key.strip_prefix('/')).unwrap_or_default();
        let files = self.files.read(cx).value.clone();
        let exists = files.is_some_and(|listing| {
            let paths = listing.files.iter().map(|file| parent(&artifacts::display_path(&file.filename)).to_owned());
            paths.chain(self.made(cx)).any(|folder| within(&folder, selected))
        });
        if exists { selected.into() } else { String::new() }
    }

    pub(super) fn new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.folder(cx);
        let title = if folder.is_empty() { "New Folder".to_owned() } else { format!("New Folder in {folder}") };
        let name = cx.new(|cx| InputState::new(window, cx));
        let owner = cx.weak_entity();
        let form = cx.new(|cx| {
            cx.subscribe_in(&name, window, |form: &mut Form, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    form.create(window, cx)
                }
            })
            .detach();
            Form {
                owner,
                folder,
                name: name.clone(),
                error: None,
            }
        });
        window.open_dialog(cx, move |dialog, _, _| dialog.centered().title(title.clone()).child(form.clone()));
        name.update(cx, |name, cx| name.focus(window, cx));
    }

    fn make(&mut self, folder: &str, name: &str, cx: &mut Context<Self>) -> Result<(), &'static str> {
        let Some(listing) = self.files.read(cx).value.clone().filter(|listing| listing.writable) else {
            return Err("This execution no longer accepts files.");
        };
        let path = named(folder, name, &listing.files, &self.made(cx))?;
        self.closed.remove(&format!("/{folder}"));
        self.selected = Some(format!("/{path}"));
        self.media = false;
        self.change_made(cx, |made| {
            made.insert(path);
        });
        Ok(())
    }

    /// Moves a dropped row into `folder`, one file after another, stopping at the first the host refuses.
    pub(super) fn relocate(&mut self, dragged: &Dragged, folder: &str, cx: &mut Context<Self>) {
        if !dragged.moves(&self.execution, folder) {
            return;
        }
        let Some(listing) = self.files.read(cx).value.clone().filter(|listing| listing.writable) else { return };
        let Some(host) = self.session.read(cx).client.clone() else { return };
        let title = name(&dragged.path).to_owned();
        let moves = match moves(dragged, folder, &listing.files, &self.made(cx)) {
            Ok(moves) => moves,
            Err(error) => return self.notify_transfer(title, Notification::error(error), cx),
        };
        let (dragged, folder) = (dragged.clone(), folder.to_owned());
        client::unary(cx, async move { transfer::relocate(&host, moves).await }, move |this, result, cx| {
            match result {
                Ok(()) => this.relocated(&dragged, &folder, cx),
                Err(error) => this.notify_transfer(title, Notification::error(crate::client::reason(&error).to_owned()), cx),
            }
            this.session.update(cx, |session, cx| session.invalidate(Change::Runtime, cx));
        })
        .detach();
    }

    /// Follows a finished move: a moved folder keeps its empty subfolders and which are closed, and the folder a
    /// file left stays even when that was its last.
    fn relocated(&mut self, dragged: &Dragged, folder: &str, cx: &mut Context<Self>) {
        let target = join(folder, name(&dragged.path));
        self.closed.remove(&format!("/{folder}"));
        let left = parent(&dragged.path).to_owned();
        if dragged.file.is_none() {
            let follow = |path: &str| within(path, &dragged.path).then(|| format!("{target}{}", &path[dragged.path.len()..]));
            self.closed = self.closed.drain().map(|key| follow(&key[1..]).map_or(key, |path| format!("/{path}"))).collect();
            self.selected = Some(format!("/{target}"));
            self.change_made(cx, |made| *made = std::mem::take(made).into_iter().map(|path| follow(&path).unwrap_or(path)).collect());
        }
        if !left.is_empty() {
            self.change_made(cx, |made| {
                made.insert(left);
            });
        }
        cx.notify()
    }
}

#[cfg(test)]
mod tests {
    use super::{ArtifactMetadata, ArtifactState, BTreeSet, Dragged, moves, named};

    fn files(names: &[&str]) -> Vec<ArtifactMetadata> {
        names
            .iter()
            .map(|&name| ArtifactMetadata {
                artifact_id: name.into(),
                filename: name.into(),
                ..Default::default()
            })
            .collect()
    }

    #[test]
    fn a_folder_moves_with_everything_in_it() {
        let mut files = files(&["logs/a.txt", "logs/deep/b.txt", "logs2/c.txt", "d.txt"]);
        let folder = Dragged {
            execution: None,
            path: "logs".into(),
            file: None,
        };
        let into = |target: &str| folder.moves(&None, target);
        let expected = [("logs/a.txt", "logs2/logs/a.txt"), ("logs/deep/b.txt", "logs2/logs/deep/b.txt")];
        let expected = expected.map(|(id, path)| (id.to_owned(), path.to_owned()));
        assert_eq!(moves(&folder, "logs2", &files, &BTreeSet::new()).unwrap(), expected);
        assert!(!into("logs") && !into("logs/deep") && !into("") && into("logs2") && !folder.moves(&Some("other".into()), "logs2"));
        // What an interrupted move left behind follows the rest, but no file lands on another.
        files[0].filename = "logs2/logs/a.txt".into();
        assert_eq!(moves(&folder, "logs2", &files, &BTreeSet::new()).unwrap(), expected[1..]);
        files[2].filename = "logs/A.txt".into();
        assert!(moves(&folder, "logs2", &files, &BTreeSet::new()).unwrap_err().contains("Two files"));
        files[2].filename = "logs2/Logs".into();
        assert!(moves(&folder, "logs2", &files, &BTreeSet::new()).unwrap_err().contains("already"));
        files[2].filename = "logs2/c.txt".into();
        files[1].state = ArtifactState::Growing as i32;
        assert!(moves(&folder, "logs2", &files, &BTreeSet::new()).unwrap_err().contains("logs/deep/b.txt"));
        let file = Dragged {
            execution: None,
            path: "d.txt".into(),
            file: Some("d.txt".into()),
        };
        assert_eq!(moves(&file, "logs", &files, &BTreeSet::new()).unwrap(), [("d.txt".into(), "logs/d.txt".into())]);
    }

    #[test]
    fn folder_names_stay_one_segment_and_never_clash() {
        let (files, made) = (files(&["logs/a.txt", "b.txt"]), BTreeSet::from(["empty".to_owned()]));
        assert_eq!(named("logs", " new ", &files, &made).unwrap(), "logs/new");
        for name in ["", " ", ".", "..", "a/b", "a\\b", "C:", "AUX", "Failed?", "end.", "logs", "LOGS", "b.txt", "empty"] {
            assert!(named("", name, &files, &made).is_err(), "{name:?}");
        }
    }
}
