// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{
    Memory, Template, new_cycle,
    review::{self, Review},
};
use crate::{
    client,
    cycles::Picker,
    parameters::Editor,
    state::{Change, Session},
};
use component::scroll::ScrollableElement as _;
use component::{
    ActiveTheme, Disableable, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use dokime_client_internal as api;
use gpui_kit::{assets::IconName, *};
use std::rc::Rc;

pub(super) fn open(session: Entity<Session>, template: Rc<Template>, window: &mut Window, cx: &mut App) {
    let title = template.metadata.label.clone();
    let form = cx.new(|cx: &mut Context<Form>| {
        cx.subscribe(&session, |this, _, change: &Change, cx| {
            if *change == Change::Connection {
                this.disconnected = true;
                cx.notify()
            }
        })
        .detach();
        let editor = Editor::new(&template.parameters, window, cx);
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Search Parameters"));
        cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify()
            }
        })
        .detach();
        let files = template
            .files
            .iter()
            .map(|file| {
                cx.new(|cx| {
                    InputState::new(window, cx).default_value(file.default_value.clone().unwrap_or_default()).placeholder("File Path")
                })
            })
            .collect::<Vec<_>>();
        for input in editor.inputs().chain(&files) {
            cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.error = None;
                    cx.notify()
                }
            })
            .detach();
        }
        let id = template.metadata.identifier.clone();
        let handle = window.window_handle();
        client::unary(
            cx,
            async move {
                let path = crate::paths::ApplicationPaths::resolve(crate::paths::DEFAULT_APPLICATION_ID)?;
                let store = crate::settings::Store::new(crate::settings::path(&path.root));
                let values = crate::settings::load(store.path())?.parameters.and_then(|mut v| v.remove(&id));
                Ok::<_, std::io::Error>((store, values))
            },
            move |this, result, cx| {
                match result {
                    Ok((store, values)) => {
                        this.store = Some(store);
                        if !this.busy
                            && this.review.is_none()
                            && let Some(values) = values
                        {
                            let _ = handle.update(cx, |_, window, cx| this.editor.restore(&values, window, cx));
                        }
                    }
                    Err(_) => this.error = Some("Could not load remembered parameters.".into()),
                }
                cx.notify()
            },
        )
        .detach();

        Form {
            session,
            template,
            editor,
            filter,
            changed_only: false,
            closed: Default::default(),
            files,
            review: None,
            picker: None,
            creating: None,
            store: None,
            error: None,
            busy: false,
            disconnected: false,
            width: px(0.),
        }
    });
    window.open_dialog(cx, move |dialog, window, cx| {
        let footer = form.update(cx, |form, cx| form.footer(cx));
        let owner = form.clone();
        let width = (window.rem_size() * 56.).min(window.viewport_size().width - px(48.));
        form.update(cx, |form, _| form.width = width);
        dialog.centered().width(width).title(title.clone()).child(form.clone()).footer(footer).on_ok(move |_, w, cx| {
            owner.update(cx, |form, cx| form.next(w, cx));
            false
        })
    });
}

struct Form {
    session: Entity<Session>,
    template: Rc<Template>,
    editor: Editor,
    /// Narrows long templates: a search over the parameters, only changed ones, and folded groups.
    filter: Entity<InputState>,
    changed_only: bool,
    closed: std::collections::HashSet<String>,
    files: Vec<Entity<InputState>>,
    store: Option<crate::settings::Store>,
    review: Option<Review>,
    picker: Option<Entity<Picker>>,
    /// The inline New Cycle form, shown in place of the open cycles so no third dialog opens.
    creating: Option<Entity<new_cycle::Form>>,
    busy: bool,
    disconnected: bool,
    error: Option<String>,
    /// The dialog's width, which decides how many columns the fields take.
    width: Pixels,
}
impl Form {
    fn toggle_new_cycle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.creating.take().is_none() {
            let session = self.session.clone();
            let picker = self.picker.clone();
            let form = cx.new(|cx| new_cycle::Form::new(session, picker, window, cx));
            cx.subscribe(&form, |this, _, _: &new_cycle::Created, cx| {
                this.creating = None;
                cx.notify()
            })
            .detach();
            self.creating = Some(form);
        }
        cx.notify()
    }

    fn selection(&self, cx: &App) -> Result<api::RegisteredSelection, String> {
        let t = &self.template;
        let mut files = vec![];
        for (definition, input) in t.files.iter().zip(&self.files) {
            let value = input.read(cx).value();
            let path = value.trim();
            let meta = definition.metadata.as_ref().ok_or("Missing file definition.")?;
            if definition.required && path.is_empty() {
                return Err(format!("Choose {}.", meta.label));
            }
            if path == definition.default_value.as_deref().unwrap_or_default() {
                continue;
            }
            let kind = if path.is_empty() {
                api::selected_file_kind::Kind::Clear(Default::default())
            } else {
                api::selected_file_kind::Kind::Value(path.into())
            };
            files.push(api::RegisteredSelectionFilesEntry {
                key: meta.identifier.clone(),
                value: Some(api::SelectedFile {
                    kind: Some(api::SelectedFileKind { kind: Some(kind) }),
                }),
            });
        }

        Ok(api::RegisteredSelection {
            suite_id: t.suite_id.clone(),
            template_id: t.metadata.identifier.clone(),
            parameters: self.editor.values(cx)?,
            files,
        })
    }

    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.disconnected || self.review.is_some() {
            return;
        }
        let Some(host) = self.session.read(cx).client.clone() else { return };
        let selection = match self.selection(cx) {
            Ok(s) => s,
            Err(e) => {
                self.error = Some(e);
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.error = None;
        cx.notify();
        let handle = window.window_handle();
        client::unary(cx, review::preview(host, selection, self.template.parameters.clone()), move |this, result, cx| {
            this.busy = false;
            match result {
                Ok(review) => {
                    this.review = Some(review);
                    if this.picker.is_none() {
                        let selected = this.template.target.clone().or_else(|| cx.global::<Memory>().last.clone());
                        let _ = handle.update(cx, |_, window, cx| {
                            this.picker = Some(cx.new(|cx| Picker::new(&this.session, selected, window, cx)));
                        });
                        if let Some(picker) = &this.picker {
                            cx.observe(picker, |_, _, cx| cx.notify()).detach()
                        }
                    }
                }
                Err(e) => this.error = Some(e.message().into()),
            }
            cx.notify()
        })
        .detach()
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.disconnected {
            return;
        }
        let Some(target) = self.picker.as_ref().and_then(|p| p.read(cx).target(cx)) else { return };
        let Some(host) = self.session.read(cx).client.clone() else { return };
        let Some(review) = &self.review else { return };
        let id = target.cycle_id.clone();
        let name = target.metadata.as_ref().map_or("Untitled Cycle", |m| &m.label).to_owned();
        self.busy = true;
        self.error = None;
        cx.notify();
        let handle = window.window_handle();
        client::unary(cx, review::add(host, id.clone(), review.selection.clone()), move |this, result, cx| {
            this.busy = false;
            match result {
                Ok(_) if this.disconnected => return,
                Ok(count) => {
                    this.remember(cx);
                    cx.global_mut::<Memory>().last = Some(id.clone());
                    this.session.update(cx, |s, cx| s.invalidate(Change::Runtime, cx));
                    let _ = handle.update(cx, |_, window, cx| {
                        window.close_dialog(cx);
                        review::notify(this.session.clone(), id, name, count, window, cx);
                    });
                }
                Err(e) => this.error = Some(e.message().into()),
            }
            cx.notify()
        })
        .detach()
    }

    fn remember(&mut self, cx: &mut Context<Self>) {
        if let Some(store) = self.store.take() {
            let id = self.template.metadata.identifier.clone();
            let values = self.editor.overrides(cx);
            cx.background_spawn(async move {
                if store
                    .update(|s| {
                        let parameters = s.parameters.get_or_insert_with(Default::default);
                        if values.is_empty() {
                            parameters.remove(&id);
                        } else {
                            parameters.insert(id, values);
                        }
                        Ok(())
                    })
                    .is_err()
                {
                    tracing::warn!("Could not save parameter overrides");
                }
            })
            .detach();
        }
    }

    fn configure(&self, error: Option<(&str, &str)>, cx: &Context<Self>) -> Div {
        let t = &self.template;
        let mut body = v_flex().gap_3().child(t.metadata.description.clone());
        if !t.parameters.is_empty() {
            body = body.child(self.parameters(error, cx));
        }
        for (i, (file, input)) in t.files.iter().zip(&self.files).enumerate() {
            let input = input.clone();
            let label = file.metadata.as_ref().map_or("File", |m| &m.label).to_owned();
            body = body
                .child(label.clone())
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().child(Input::new(&input).min_h(crate::settings_page::control_height(cx)).disabled(self.busy)))
                        .child(
                            Button::new(("file", i))
                                .min_h(crate::settings_page::control_height(cx))
                                .disabled(self.busy)
                                .label("Choose")
                                .on_click(move |_, window, cx| {
                                    let picker = cx.prompt_for_paths(PathPromptOptions {
                                        files: true,
                                        directories: false,
                                        multiple: false,
                                        prompt: None,
                                    });
                                    let input = input.clone();
                                    window
                                        .spawn(cx, async move |cx| {
                                            if let Ok(Ok(Some(paths))) = picker.await
                                                && let Some(path) = paths.first()
                                            {
                                                let _ = cx.update(|window, cx| {
                                                    input.update(cx, |s, cx| s.set_value(path.to_string_lossy().into_owned(), window, cx))
                                                });
                                            }
                                        })
                                        .detach();
                                }),
                        ),
                )
                .children(
                    error
                        .filter(|(id, _)| file.metadata.as_ref().is_some_and(|m| m.identifier == *id))
                        .map(|(_, e)| div().text_sm().text_color(cx.theme().danger).child(e.to_owned())),
                );
        }

        body
    }
    /// The search and Changed Only switch, shown once a template has more than a handful of
    /// parameters; they stay above the scrolling fields.
    fn toolbar(&self, cx: &Context<Self>) -> Option<Div> {
        (self.template.parameters.len() > SEARCHABLE).then(|| {
            h_flex()
                .gap_3()
                .items_center()
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(&self.filter)
                            .min_h(crate::settings_page::control_height(cx))
                            .prefix(component::Icon::new(IconName::Search).small())
                            .cleanable(true),
                    ),
                )
                .child(component::switch::Switch::new("changed-only").label("Changed Only").checked(self.changed_only).on_change(
                    cx.listener(|this, on: &bool, _, cx| {
                        this.changed_only = *on;
                        cx.notify()
                    }),
                ))
        })
    }

    /// The parameter fields, grouped by their declared group (each group folds), with a search
    /// and a Changed Only switch once a template has more than a handful.
    fn parameters(&self, error: Option<(&str, &str)>, cx: &Context<Self>) -> Div {
        let count = self.template.parameters.len();
        let query = if count > SEARCHABLE { self.filter.read(cx).value().to_string() } else { String::new() };
        let changed_only = self.changed_only && count > SEARCHABLE;
        let groups = crate::parameters::groups(self.editor.parameters(), &query, |i| !changed_only || self.editor.changed(i, cx));
        let mut out = v_flex().gap_4();
        if groups.is_empty() {
            return out.child(crate::components::notice_card(crate::components::Notice::Empty("No Parameters Match".into()), cx));
        }
        let titled = groups.len() > 1 || groups.iter().any(|(g, _)| !g.is_empty());
        let columns = self.columns(cx);
        for (group, shown) in groups {
            let open = !query.is_empty() || !self.closed.contains(&group);
            if titled {
                let name = if group.is_empty() { "Other".to_owned() } else { group.clone() };
                let key = group.clone();
                out = out.child(
                    h_flex()
                        .id(SharedString::from(format!("group-{name}")))
                        .gap_2()
                        .items_center()
                        .cursor_pointer()
                        .child(component::Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).small())
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                        .child(div().text_sm().text_color(cx.theme().muted_foreground).child(shown.len().to_string()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.closed.remove(&key) {
                                this.closed.insert(key.clone());
                            }
                            cx.notify()
                        })),
                );
            }
            if open {
                out = out.child(self.editor.render(error, self.busy, columns, &shown, cx));
            }
        }
        out
    }

    /// Two columns of fields while the dialog is wide enough and the density isn't Touch.
    fn columns(&self, cx: &App) -> u16 {
        let touch = matches!(cx.try_global::<crate::settings_page::file::Density>(), Some(crate::settings_page::file::Density::Touch));
        if touch || self.width < cx.theme().font_size * 44. || self.template.parameters.len() < 4 { 1 } else { 2 }
    }
    fn footer(&self, cx: &Context<Self>) -> Div {
        // The body keeps a scrollbar gutter, so the footer ends on the same right edge as its rows.
        let footer = h_flex().justify_end().gap_2().pr_3();
        if self.disconnected {
            return footer;
        }
        if self.review.is_some()
            && let Some(picker) = &self.picker
        {
            let disabled = self.busy || picker.read(cx).target(cx).is_none();
            footer
                .child(Button::new("back").min_h(crate::settings_page::control_height(cx)).label("Back").disabled(self.busy).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.review = None;
                        this.error = None;
                        cx.notify()
                    }),
                ))
                .child(
                    Button::new("finish")
                        .min_h(crate::settings_page::control_height(cx))
                        .primary()
                        .icon(IconName::Plus)
                        .label("Add to Cycle")
                        .disabled(disabled)
                        .on_click(cx.listener(|this, _, w, cx| this.add(w, cx))),
                )
        } else {
            footer
                .child(
                    Button::new("cancel")
                        .min_h(crate::settings_page::control_height(cx))
                        .label("Cancel")
                        .on_click(|_, w, cx| w.close_dialog(cx)),
                )
                .child(
                    Button::new("next")
                        .min_h(crate::settings_page::control_height(cx))
                        .primary()
                        .label("Next")
                        .icon(IconName::ArrowRight)
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _, w, cx| this.next(w, cx))),
                )
        }
    }
}
/// Templates with more parameters than this get a search and a Changed Only switch.
const SEARCHABLE: usize = 8;

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let form = v_flex().gap_3();
        if self.disconnected {
            return form.child("The backend changed. Reopen the dialog to continue.");
        }
        let reviewing = self.review.is_some();
        let step = |name: &'static str, active| {
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if active { cx.theme().foreground } else { cx.theme().muted_foreground })
                .child(name)
        };
        let steps = h_flex()
            .gap_3()
            .child(step("Configure", !reviewing))
            .child(component::Icon::new(IconName::ChevronRight))
            .child(step("Add to Cycle", reviewing));
        let mut error = self.error.as_deref();
        let body = if let (Some(review), Some(picker)) = (&self.review, &self.picker) {
            review.render(picker.clone(), self.creating.clone(), self.busy, cx.listener(|this, _, w, cx| this.toggle_new_cycle(w, cx)), cx)
        } else {
            let t = &self.template;
            let field_error = error.and_then(|message| {
                t.parameters
                    .iter()
                    .filter_map(|p| p.metadata.as_ref())
                    .chain(t.files.iter().filter_map(|f| f.metadata.as_ref()))
                    .filter(|m| !m.label.is_empty() && !m.identifier.is_empty())
                    .find_map(|m| {
                        if message.contains(&m.label) {
                            Some((m.identifier.as_str(), message.to_owned()))
                        } else if message.split_whitespace().any(|word| word == m.identifier) {
                            Some((m.identifier.as_str(), message.replace(&m.identifier, &m.label)))
                        } else {
                            None
                        }
                    })
            });
            if field_error.is_some() {
                error = None
            }
            self.configure(field_error.as_ref().map(|(id, msg)| (*id, msg.as_str())), cx)
        };
        // Steps and search stay put while the fields scroll, so long templates keep their bearings.
        let toolbar = if reviewing { None } else { self.toolbar(cx) };
        let body = div()
            .id("configure-body")
            .max_h((window.viewport_size().height - window.rem_size() * 18.).max(window.rem_size() * 12.))
            .pr_3()
            .overflow_y_scrollbar()
            .child(body);
        form.child(steps)
            .children(toolbar)
            .child(body)
            .children(error.map(|e| div().text_sm().text_color(cx.theme().danger).child(e.to_owned())))
    }
}
