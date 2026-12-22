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
    components::{FoldTitle, Line},
    cycles::Picker,
    parameters::{Editor, files::Files},
    state::{Change, Session},
};
use component::{
    ActiveTheme, Disableable, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use dokime_client_internal as api;
use dokime_sdk::ValueType;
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
        let (files, values): (Vec<_>, Vec<_>) = template.parameters.iter().cloned().partition(|p| p.r#type() == ValueType::File);
        let editor = Editor::new(&values, window, cx);
        let files =
            cx.new(|_| Files::new(session.clone(), template.suite_id.clone(), template.metadata.identifier.clone(), files.into_iter()));
        cx.observe(&files, |this, _, cx| {
            this.error = None;
            cx.notify()
        })
        .detach();
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Search Parameters"));
        cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify()
            }
        })
        .detach();
        for input in editor.inputs() {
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
            files,
            filter,
            changed_only: false,
            closed: Default::default(),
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
            owner.update(cx, |form, cx| match form.review {
                Some(_) if form.creating.is_some() => form.finish(w, cx),
                _ => form.next(w, cx),
            });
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
    files: Entity<Files>,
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
            let form = cx.new(|cx| new_cycle::Form::new(session, true, window, cx));
            cx.observe(&form, |_, _, cx| cx.notify()).detach();
            let handle = window.window_handle();
            // The cases go into the cycle as soon as it exists.
            cx.subscribe(&form, move |this, _, created: &new_cycle::Created, cx| {
                this.creating = None;
                let (id, name) = (created.id.clone(), created.name.clone());
                if let Some(picker) = this.picker.clone() {
                    let id = id.clone();
                    let _ = handle.update(cx, |_, window, cx| picker.update(cx, |p, cx| p.select(id, window, cx)));
                }
                this.add(id, name, handle, cx)
            })
            .detach();
            self.creating = Some(form);
        }
        cx.notify()
    }

    fn selection(&self, cx: &App) -> Result<api::RegisteredSelection, String> {
        let t = &self.template;
        let mut parameters = self.editor.values(cx)?;
        parameters.extend(self.files.read(cx).values()?);
        Ok(api::RegisteredSelection {
            suite_id: t.suite_id.clone(),
            template_id: t.metadata.identifier.clone(),
            parameters,
        })
    }

    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.disconnected || self.review.is_some() || self.files.read(cx).uploading() {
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
                Err(e) => this.error = Some(crate::client::reason(&e).into()),
            }
            cx.notify()
        })
        .detach()
    }

    /// Whether a request of this dialog, or of the New Cycle form in it, is under way.
    fn working(&self, cx: &App) -> bool {
        self.busy || self.creating.as_ref().is_some_and(|form| form.read(cx).busy())
    }

    /// The last step's one action: create the new cycle, which then takes the cases, or add them
    /// to the open cycle chosen.
    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(form) = self.creating.clone() {
            return form.update(cx, |form, cx| form.create(window, cx));
        }
        let Some(target) = self.picker.as_ref().and_then(|p| p.read(cx).target(cx)) else { return };
        let name = target.metadata.as_ref().map_or("Untitled Cycle", |m| &m.label).to_owned();
        self.add(target.cycle_id.clone(), name, window.window_handle(), cx)
    }

    fn add(&mut self, id: String, name: String, handle: AnyWindowHandle, cx: &mut Context<Self>) {
        if self.busy || self.disconnected {
            return;
        }
        let Some(host) = self.session.read(cx).client.clone() else { return };
        let Some(review) = &self.review else { return };
        self.busy = true;
        self.error = None;
        cx.notify();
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
                Err(e) => this.error = Some(crate::client::reason(&e).into()),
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
        let files = self.files.read(cx);
        let files: Vec<usize> = crate::parameters::groups(files.parameters(), &query, |i| !changed_only || files.changed(i))
            .into_iter()
            .flat_map(|(_, shown)| shown)
            .collect();
        let mut out = v_flex().gap_3();
        if groups.is_empty() && files.is_empty() {
            return out.child(crate::components::notice_card(crate::components::Notice::Empty("No Parameters Match".into()), cx));
        }
        let titled = groups.len() > 1 || groups.iter().any(|(g, _)| !g.is_empty());
        let columns = self.columns(cx);
        for (group, shown) in groups {
            let open = !query.is_empty() || !self.closed.contains(&group);
            if titled {
                let name = if group.is_empty() { "Other".to_owned() } else { group.clone() };
                out = out.child(self.heading(name, group, shown.len(), open, cx));
            }
            if open {
                out = out.child(self.editor.render(error, self.busy, columns, &shown, cx));
            }
        }
        if !files.is_empty() {
            let open = !query.is_empty() || !self.closed.contains(FILES);
            out = out.child(self.heading("Files".into(), FILES.into(), files.len(), open, cx));
            if open {
                out = out.child(Files::render(&self.files, &files, error, self.busy, cx));
            }
        }
        out
    }

    /// A group's title, which folds and unfolds it.
    fn heading(&self, name: String, key: String, count: usize, open: bool, cx: &Context<Self>) -> Stateful<Div> {
        let line = Line {
            family: cx.theme().font_family.clone(),
            weight: FontWeight::SEMIBOLD,
            size: 1.,
        };
        let title = FoldTitle {
            title: name.into(),
            count: count.to_string().into(),
            line,
            open,
        };
        title.render(cx).id(SharedString::from(format!("group-{key}"))).cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
            if !this.closed.remove(&key) {
                this.closed.insert(key.clone());
            }
            cx.notify()
        }))
    }

    /// Two columns of fields while the dialog is wide enough and the density isn't Touch, three
    /// for many parameters.
    fn columns(&self, cx: &App) -> u16 {
        let touch = matches!(cx.try_global::<crate::settings_page::file::Density>(), Some(crate::settings_page::file::Density::Touch));
        let rem = cx.theme().font_size;
        match self.editor.parameters().count() {
            _ if touch || self.width < rem * 44. => 1,
            0 | 1 => 1,
            7.. if self.width >= rem * 54. => 3,
            _ => 2,
        }
    }
    fn footer(&self, cx: &Context<Self>) -> Div {
        // The body keeps a scrollbar gutter, so the footer ends on the same right edge as its rows.
        let footer = h_flex().justify_end().gap_2().pr(crate::components::SCROLL_GUTTER);
        if self.disconnected {
            return footer;
        }
        if self.review.is_some()
            && let Some(picker) = &self.picker
        {
            let working = self.working(cx);
            let creating = self.creating.is_some();
            let disabled = working || !creating && picker.read(cx).target(cx).is_none();
            footer
                .child(Button::new("back").min_h(crate::settings_page::control_height(cx)).label("Back").disabled(working).on_click(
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
                        .label(if creating { "Create and Add" } else { "Add to Cycle" })
                        .disabled(disabled)
                        .on_click(cx.listener(|this, _, w, cx| this.finish(w, cx))),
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
                        .disabled(self.busy || self.files.read(cx).uploading())
                        .on_click(cx.listener(|this, _, w, cx| this.next(w, cx))),
                )
        }
    }
}
/// Templates with more parameters than this get a search and a Changed Only switch.
const SEARCHABLE: usize = 8;
/// The fold key of the Files group, which no declared group can have.
const FILES: &str = "\0files";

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
            review.render(
                picker.clone(),
                self.creating.clone(),
                self.working(cx),
                cx.listener(|this, _, w, cx| this.toggle_new_cycle(w, cx)),
                cx,
            )
        } else {
            let t = &self.template;
            let field_error = error.and_then(|message| {
                t.parameters
                    .iter()
                    .filter_map(|p| p.metadata.as_ref())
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
        let body = crate::components::scroll_column(
            div()
                .id("configure-body")
                .max_h((window.viewport_size().height - window.rem_size() * 18.).max(window.rem_size() * 12.))
                .child(body),
        );
        form.child(steps)
            .children(toolbar)
            .child(body)
            .children(error.map(|e| div().text_sm().text_color(cx.theme().danger).child(e.to_owned())))
    }
}
