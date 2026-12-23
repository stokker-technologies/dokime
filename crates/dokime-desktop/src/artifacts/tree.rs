// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{folders::Dragged, *};
use dokime_presentation::format;

#[derive(Clone)]
struct Row {
    key: String,
    name: String,
    depth: usize,
    file: Option<ArtifactMetadata>,
}

impl Row {
    /// Its path from the top level.
    fn path(&self) -> String {
        self.file.as_ref().map_or_else(|| self.key[1..].to_owned(), |file| artifacts::display_path(&file.filename))
    }

    /// The folder something dropped on it goes into: itself, or the one a file is in.
    fn folder(&self) -> String {
        let path = self.path();
        if self.file.is_some() { folders::parent(&path).to_owned() } else { path }
    }
}

fn flatten(folder: &Folder<'_>, path: &str, depth: usize, closed: &HashSet<String>, rows: &mut Vec<Row>) {
    let mut folders = folder.folders.iter().collect::<Vec<_>>();
    folders.sort_by_cached_key(|(name, _)| {
        let mut key = String::new();
        let mut rest = name.as_str();
        while !rest.is_empty() {
            let n = rest.bytes().take_while(u8::is_ascii_digit).count();
            if n > 0 {
                let digits = rest[..n].trim_start_matches('0');
                key.push_str(&format!("0{:08}{digits}", digits.len()));
                rest = &rest[n..];
            } else {
                let c = rest.chars().next().unwrap();
                key.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
        key
    });
    for (name, sub) in folders {
        let key = format!("{path}/{name}");
        rows.push(Row {
            key: key.clone(),
            name: name.clone(),
            depth,
            file: None,
        });
        if !closed.contains(&key) {
            flatten(sub, &key, depth + 1, closed, rows)
        }
    }
    rows.extend(folder.files.iter().map(|(name, f)| Row {
        key: f.artifact_id.clone(),
        name: name.clone(),
        depth,
        file: Some((*f).clone()),
    }));
}

fn icon(file: &ArtifactMetadata) -> IconName {
    match artifacts::media_kind(file) {
        Some("image") => IconName::Image,
        Some("audio") => IconName::Music,
        Some(_) => IconName::Video,
        None => match file.filename.rsplit('.').next().unwrap_or_default().to_ascii_lowercase().as_str() {
            "json" => IconName::FileBraces,
            "csv" => IconName::FileSpreadsheet,
            "txt" | "md" | "log" => IconName::FileText,
            _ => IconName::File,
        },
    }
}

impl Artifacts {
    fn activate(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.selected = Some(row.key.clone());
        if let Some(file) = &row.file {
            self.open(file, window, cx);
        } else if !self.closed.remove(&row.key) {
            self.closed.insert(row.key.clone());
        }
        cx.notify();
    }

    fn actions(&self, file: &ArtifactMetadata, cx: &Context<Self>) -> Div {
        let save = file.clone();
        let external = file.clone();
        h_flex()
            .gap_1()
            .flex_shrink_0()
            .child(tool(cx, "download", "Download", IconName::Download).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.save(&save, cx)
            })))
            .when(external_extension(file).is_some(), |d| {
                d.child(tool(cx, "external", "Open Externally", IconName::ExternalLink).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.external(&external, cx)
                })))
            })
    }

    fn row(&self, row: &Row, writable: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let closed = self.closed.contains(&row.key);
        let selected = self.selected.as_ref() == Some(&row.key);
        let open = row.clone();
        let mut line = h_flex()
            .w_full()
            .id(SharedString::from(row.key.clone()))
            .h(crate::settings_page::row_height(cx))
            .px_2()
            .flex_shrink_0()
            .cursor_pointer()
            .when(selected, |d| d.bg(theme.ring.opacity(0.2)))
            .when(!selected, |d| d.hover(|d| d.bg(theme.muted)))
            .on_click(cx.listener(move |this, _, w, cx| this.activate(&open, w, cx)))
            .children((0..row.depth.min(8)).map(|_| div().ml_3().w_3().h_full().border_l_1().border_color(theme.border)))
            .child(
                div()
                    .w_6()
                    .flex_shrink_0()
                    .when(row.file.is_none(), |d| d.child(if closed { IconName::ChevronRight } else { IconName::ChevronDown })),
            )
            .child(
                div()
                    .mr_2()
                    .text_color(if row.file.is_none() { theme.ring } else { theme.muted_foreground })
                    .child(row.file.as_ref().map_or(if closed { IconName::Folder } else { IconName::FolderOpen }, icon)),
            )
            .child(
                h_flex()
                    .id(if row.file.is_some() { "open" } else { "folder" })
                    .flex_1()
                    .min_w_0()
                    .gap_3()
                    .tooltip({
                        let name = row.file.as_ref().map_or_else(|| row.name.clone(), |file| artifacts::titled(row.name.clone(), file));
                        move |w, cx| component::tooltip::Tooltip::new(name.clone()).build(w, cx)
                    })
                    .child(div().flex_none().max_w_full().truncate().child(row.name.clone()))
                    .children(row.file.as_ref().filter(|file| !file.caption.is_empty()).map(|file| {
                        let caption = SharedString::from(&file.caption);
                        div().min_w_0().truncate().text_sm().text_color(theme.muted_foreground).child(caption.clone()).test_text(caption)
                    }))
                    .test_support()
                    .test_text(row.name.clone()),
            );
        if let Some(file) = &row.file {
            let time = file
                .created_at
                .map_or_else(String::new, |t| format::timestamp(&t, None, None, None, crate::document::local_offset(t.seconds)));
            line = line
                .child(
                    h_flex()
                        .gap_3()
                        .mx_2()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(artifacts::size(file.size_bytes))
                        .child(time),
                )
                .child(self.actions(file, cx))
        }
        if writable {
            let folder = row.folder();
            let highlight = theme.ring.opacity(0.35);
            let execution = self.execution.clone();
            let dragged = Dragged {
                execution: execution.clone(),
                path: row.path(),
                file: row.file.as_ref().map(|file| file.artifact_id.clone()),
            };
            line = line
                .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                .drag_over::<Dragged>({
                    let folder = folder.clone();
                    move |style, dragged, _, _| if dragged.moves(&execution, &folder) { style.bg(highlight) } else { style }
                })
                .on_drop({
                    let folder = folder.clone();
                    cx.listener(move |this, dragged: &Dragged, _, cx| this.relocate(dragged, &folder, cx))
                });
            if row.file.is_none() {
                line = line
                    .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(highlight))
                    .on_drop(cx.listener(move |this, paths: &ExternalPaths, _, cx| this.upload(&folder, paths.paths().to_vec(), cx)));
            }
        }
        line.test_support()
    }

    fn gallery(&mut self, files: Vec<&ArtifactMetadata>, cx: &mut Context<Self>) -> Div {
        let mut grid = h_flex().flex_wrap().items_start().gap_3().p_3();
        for file in files {
            let id = file.artifact_id.clone();
            let open = file.clone();
            let name = artifacts::display_path(&file.filename);
            let mut preview = h_flex().justify_center().bg(cx.theme().muted).w_full().h(px(128.));
            if artifacts::media_kind(file) == Some("image")
                && let Some(host) = self.session.read(cx).client.clone()
            {
                let image = self.thumbnails.entry(id.clone()).or_insert_with(|| cx.new(|cx| Picture::new(host, id.clone(), None, cx)));
                preview = preview.child(image.clone());
            } else {
                preview = preview.child(icon(file))
            }
            grid = grid.child(
                v_flex()
                    .id(SharedString::from(id))
                    .w(px(196.))
                    .p_1()
                    .gap_1()
                    .child(
                        v_flex()
                            .id("open")
                            .cursor_pointer()
                            .hover(|d| d.bg(cx.theme().muted))
                            .tooltip({
                                let title = artifacts::titled(name.clone(), file);
                                move |w, cx| component::tooltip::Tooltip::new(title.clone()).build(w, cx)
                            })
                            .child(preview)
                            .child(div().truncate().child(name.clone()).test_text(name))
                            .when(!file.caption.is_empty(), |d| {
                                let caption = SharedString::from(&file.caption);
                                d.child(
                                    div()
                                        .line_clamp(2)
                                        .text_ellipsis()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(caption.clone())
                                        .test_text(caption),
                                )
                            })
                            .on_click(cx.listener(move |this, _, w, cx| this.open(&open, w, cx)))
                            .test_support(),
                    )
                    .child(self.actions(file, cx)),
            );
        }
        grid
    }
}

impl Render for Artifacts {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let data = self.files.read(cx);
        let error = data.error.as_ref().map(|e| crate::client::reason(e).to_owned());
        let files = data.value.clone();
        let writable = files.as_ref().is_some_and(|l| l.writable);
        let items = files.as_ref().map_or(&[][..], |l| &l.files[..]);
        let (mut tree, media) = artifacts::tree(items);
        for path in self.made(cx) {
            path.split('/').fold(&mut tree, |folder, name| folder.folders.entry(name.into()).or_default());
        }
        let folder = self.folder(cx);
        let theme = cx.theme();
        let mut card = v_flex()
            .w_full()
            .flex_shrink_0()
            .border_1()
            .border_color(theme.border)
            .rounded(cx.theme().radius)
            .overflow_hidden()
            .when(writable, |d| {
                let ring = theme.ring;
                let execution = self.execution.clone();
                d.drag_over::<ExternalPaths>(move |style, _, _, _| style.border_color(ring))
                    .drag_over::<Dragged>(
                        move |style, dragged, _, _| if dragged.moves(&execution, "") { style.border_color(ring) } else { style },
                    )
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| this.upload("", paths.paths().to_vec(), cx)))
                    .on_drop(cx.listener(|this, dragged: &Dragged, _, cx| this.relocate(dragged, "", cx)))
            })
            .child(
                h_flex()
                    .p_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(h_flex().bg(theme.muted).p_1().rounded(cx.theme().radius).children(
                        [("Files", items.len(), false), ("Media", media.len(), true)].into_iter().map(|(label, n, media)| {
                            Button::new(label)
                                .h(crate::settings_page::control_height(cx))
                                .label(format!("{label}  {n}"))
                                .when(self.media != media, |b| b.ghost())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.media = media;
                                    cx.notify()
                                }))
                        }),
                    ))
                    .child(div().flex_1())
                    // Where uploads and new folders go, unless it is the top level.
                    .when(writable && !folder.is_empty(), |d| {
                        d.child(
                            Button::new("leave-folder")
                                .ghost()
                                .h(crate::settings_page::control_height(cx))
                                .icon(IconName::X)
                                .label(format!("In {folder}"))
                                .tooltip("Use the Top Level Instead")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.selected = None;
                                    cx.notify()
                                })),
                        )
                    })
                    .when(writable, |d| {
                        d.child(
                            Button::new("new-folder")
                                .h(crate::settings_page::control_height(cx))
                                .icon(IconName::FolderPlus)
                                .label("New Folder")
                                .on_click(cx.listener(|this, _, w, cx| this.new_folder(w, cx))),
                        )
                        .child(
                            Button::new("upload")
                                .h(crate::settings_page::control_height(cx))
                                .icon(IconName::Upload)
                                .label("Upload")
                                .on_click(cx.listener(|this, _, _, cx| this.choose(cx))),
                        )
                    }),
            );
        // Each tab is as tall as its content; a long file list scrolls past FILE_ROWS rows.
        let mut body = v_flex().id("artifact-body").w_full();
        if let Some(e) = error {
            body = body.child(crate::components::notice(crate::components::Notice::Failed(e.clone().into()), cx))
        } else if files.is_none() {
            body = body.child(crate::components::notice(crate::components::Notice::Loading, cx))
        }
        if files.is_some() {
            if self.media {
                body = body.child(if media.is_empty() {
                    crate::components::notice(crate::components::Notice::Empty("No Media".into()), cx).into_any_element()
                } else {
                    self.gallery(media, cx).into_any_element()
                });
            } else if tree.files.is_empty() && tree.folders.is_empty() {
                body = body.child(crate::components::notice_with(
                    crate::components::Notice::Empty("No Files".into()),
                    writable.then(|| "Drop files here to upload them.".into()),
                    cx,
                ));
            } else {
                let mut rows = vec![];
                flatten(&tree, "", 0, &self.closed, &mut rows);
                let visible_rows = rows.len().min(FILE_ROWS);
                let rows = std::rc::Rc::new(rows);
                let visible = rows.clone();
                body = body.child(
                    v_flex()
                        .id("file-tree")
                        .role(Role::Tree)
                        .aria_label("Files")
                        .w_full()
                        .track_focus(&self.focus)
                        .focus_visible(|s| s.bg(theme.muted.opacity(0.25)))
                        .child(
                            uniform_list(
                                "artifact-rows",
                                rows.len(),
                                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                    visible[range].iter().map(|row| this.row(row, writable, cx)).collect::<Vec<_>>()
                                }),
                            )
                            .track_scroll(&self.scroll)
                            .w_full()
                            .h(crate::settings_page::row_height(cx) * visible_rows as f32),
                        )
                        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, w, cx| {
                            let current = rows.iter().position(|r| Some(&r.key) == this.selected.as_ref());
                            let i = current.unwrap_or(0);
                            let row = &rows[i];
                            let next = match event.keystroke.key.as_str() {
                                "up" => i.saturating_sub(1),
                                "down" => current.map_or(0, |i| (i + 1).min(rows.len() - 1)),
                                "enter" => return this.activate(row, w, cx),
                                "left" if row.file.is_none() && !this.closed.contains(&row.key) => return this.activate(row, w, cx),
                                "left" => rows[..i].iter().rposition(|r| r.depth < row.depth).unwrap_or(i),
                                "right" if this.closed.contains(&row.key) => return this.activate(row, w, cx),
                                "right" if row.file.is_none() => i + 1,
                                _ => return,
                            };
                            this.selected = Some(rows[next].key.clone());
                            this.scroll.scroll_to_item(next, ScrollStrategy::Center);
                            cx.notify()
                        })),
                );
            }
        }
        card = card.child(body);
        v_flex().id("artifacts").w_full().child(card)
    }
}

/// The most file rows shown before the list scrolls.
const FILE_ROWS: usize = 24;
