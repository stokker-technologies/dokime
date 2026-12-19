// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{Template, context};
use crate::{
    client,
    parameters::Editor,
    route::Route,
    state::{Change, Session},
};
use component::{
    ActiveTheme, Disableable, WindowExt,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputState},
    v_flex,
};
use dokime_client_internal as api;
use dokime_sdk::Metadata;
use gpui_kit::*;
use std::rc::Rc;
use tonic::Status;

pub(crate) fn new_cycle(session: Entity<Session>, window: &mut Window, cx: &mut App) {
    open(session, None, window, cx)
}

pub(super) fn open(session: Entity<Session>, template: Option<Rc<Template>>, window: &mut Window, cx: &mut App) {
    let title = template.as_ref().map_or_else(|| "New Cycle".into(), |t| t.name());
    let form = cx.new(|cx: &mut Context<Form>| {
        cx.subscribe(&session, |this, _, change: &Change, cx| {
            if *change == Change::Connection {
                this.disconnected = true;
                cx.notify()
            }
        })
        .detach();
        let active = template.as_ref().map(|_| {
            let view = cx.weak_entity();
            cx.new(|cx| {
                crate::cycles::Cycles::picker(
                    session.clone(),
                    move |id, window, cx| {
                        let _ = view.update(cx, |form, cx| form.submit(Some(id), window, cx));
                    },
                    window,
                    cx,
                )
            })
        });
        let label = cx.new(|cx| InputState::new(window, cx).placeholder("Cycle Name"));
        let editor = Editor::new(template.as_ref().map_or(&[], |t| t.template.parameters.as_slice()), window, cx);
        let description = cx.new(|cx| InputState::new(window, cx).placeholder("Description (Optional)"));
        let mut files = vec![];
        if let Some(t) = &template {
            for file in &t.template.files {
                files.push(cx.new(|cx| {
                    InputState::new(window, cx).default_value(file.default_value.clone().unwrap_or_default()).placeholder("File Path")
                }));
            }
            if let Some(meta) = &t.template.metadata {
                let id = meta.identifier.clone();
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
                                this.store = Some(std::sync::Arc::new(store));
                                if let Some(values) = values {
                                    let _ = handle.update(cx, |_, window, cx| this.editor.restore(&values, window, cx));
                                }
                            }
                            Err(_) => this.error = Some("Could not load remembered parameters.".into()),
                        }
                        cx.notify()
                    },
                )
                .detach();
            }
        }
        Form {
            description,
            files,
            automatic: true,
            review: None,
            store: None,
            session,
            template,
            label,
            editor,
            active,
            error: None,
            busy: false,
            disconnected: false,
        }
    });
    window.open_dialog(cx, move |dialog, _, _| dialog.centered().title(title.clone()).child(form.clone()));
}
struct Review {
    target: Option<String>,
    selections: Vec<api::RegisteredSelection>,
    lines: Vec<String>,
    origins: Vec<dokime_sdk::Origin>,
}
struct Form {
    files: Vec<Entity<InputState>>,
    automatic: bool,
    review: Option<Review>,
    description: Entity<InputState>,
    store: Option<std::sync::Arc<crate::settings::Store>>,
    session: Entity<Session>,
    template: Option<Rc<Template>>,
    label: Entity<InputState>,
    editor: Editor,
    active: Option<Entity<crate::cycles::Cycles>>,
    error: Option<String>,
    busy: bool,
    disconnected: bool,
}
impl Form {
    fn submit(&mut self, target: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.disconnected {
            return;
        }
        let label = self.label.read(cx).value().trim().to_owned();
        let prepare = || -> Result<_, String> {
            if target.is_none() && label.is_empty() {
                return Err("Enter a cycle name.".into());
            }
            let mut selections = vec![];
            if let Some(t) = &self.template {
                let mut files = vec![];
                for (definition, input) in t.template.files.iter().zip(&self.files) {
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
                selections.push(api::RegisteredSelection {
                    suite_id: t.suite.identifier.clone(),
                    template_id: t.template.metadata.as_ref().ok_or("Missing template.")?.identifier.clone(),
                    parameters: self.editor.values(cx)?,
                    files,
                });
            }
            Ok((self.session.read(cx).client.clone().ok_or("Connect to a backend.")?, selections))
        };
        let (host, selections) = match prepare() {
            Ok(v) => v,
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
        if let Some(t) = &self.template
            && self.review.is_none()
        {
            let parameters = t.template.parameters.clone();
            let plan = api::SelectionPlan {
                cycle_id: target.clone().unwrap_or_default(),
                selections: selections.clone(),
                max_cases: 1000,
                ..Default::default()
            };
            client::unary(
                cx,
                async move {
                    let cases = host
                        .client()
                        .cases
                        .create_with(
                            plan,
                            true,
                            api::CasesCreateOptions {
                                context: context(&host)?,
                                ..Default::default()
                            },
                        )
                        .await?
                        .cases;
                    if cases.is_empty() {
                        return Err(Status::invalid_argument("No cases matched the selection."));
                    }
                    let lines = cases
                        .iter()
                        .enumerate()
                        .map(|(i, c)| {
                            let mut line = format!("Case {}", i + 1);
                            if let Some(dokime_sdk::origin::Kind::PluginRun(run)) = c.origin.as_ref().and_then(|o| o.kind.as_ref())
                                && let Some(case) = &run.test_case
                            {
                                for (name, value) in dokime_presentation::cycle::parameter_rows(&case.parameters, &parameters) {
                                    line.push_str(&format!(" · {name} {value}"));
                                }
                            }
                            line
                        })
                        .collect::<Vec<_>>();
                    let origins = cases
                        .into_iter()
                        .map(|c| c.origin.ok_or_else(|| Status::internal("Missing case origin.")))
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok((lines, origins))
                },
                move |this, result, cx| {
                    this.busy = false;
                    match result {
                        Ok((lines, origins)) => {
                            let direct = lines.len() == 1 && selections.iter().all(|s| s.parameters.is_empty() && s.files.is_empty());
                            this.review = Some(Review {
                                target: target.clone(),
                                selections,
                                lines,
                                origins,
                            });
                            if direct {
                                let view = cx.weak_entity();
                                let _ = handle.update(cx, |_, window, app| {
                                    window.defer(app, move |w, cx| {
                                        let _ = view.update(cx, |this, cx| this.submit(target, w, cx));
                                    });
                                });
                            }
                        }
                        Err(e) => this.error = Some(e.message().into()),
                    }
                    cx.notify()
                },
            )
            .detach();
            return;
        }
        if let Some(review) = &self.review
            && review.selections != selections
        {
            self.busy = false;
            self.review = None;
            self.error = Some("Inputs changed. Review the cases again.".into());
            cx.notify();
            return;
        }
        if let (Some(store), Some(selection)) = (self.store.clone(), selections.first()) {
            let id = selection.template_id.clone();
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
        let metadata = Metadata {
            label,
            description: self.description.read(cx).value().to_string(),
            ..Default::default()
        };
        let origins = self.review.as_ref().map_or_else(Vec::new, |review| review.origins.clone());
        client::unary(cx, submit(host, metadata, self.automatic, target, selections, origins), move |this, result, cx| {
            this.busy = false;
            match result {
                Ok(_) if this.disconnected => return,
                Ok(cycle) => {
                    let _ = handle.update(cx, |_, window, cx| window.close_dialog(cx));
                    this.session.update(cx, |s, cx| {
                        s.invalidate(Change::Runtime, cx);
                        s.navigate(
                            Route::Cycle {
                                cycle,
                                case: None,
                                execution: None,
                                focus: false,
                            },
                            cx,
                        )
                    });
                }
                Err(e) => this.error = Some(e.message().into()),
            }
            cx.notify()
        })
        .detach()
    }
}
impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.disconnected {
            return div().child("The backend changed. Reopen the dialog to continue.").into_any_element();
        }
        if let Some(Review { target, lines, .. }) = &self.review {
            let target = target.clone();
            let action = if target.is_some() {
                "Append Cases"
            } else if self.automatic {
                "Start Cycle"
            } else {
                "Create Cycle"
            };
            let actions = h_flex()
                .gap_2()
                .child(Button::new("back").label("Edit Parameters").disabled(self.busy).on_click(cx.listener(|this, _, _, cx| {
                    this.review = None;
                    cx.notify()
                })))
                .child(
                    Button::new("finish")
                        .primary()
                        .label(action)
                        .disabled(self.busy)
                        .on_click(cx.listener(move |this, _, w, cx| this.submit(target.clone(), w, cx))),
                );
            return div()
                .child(
                    v_flex()
                        .gap_3()
                        .child(format!("Review Cases ({})", lines.len()))
                        .child(v_flex().id("review").gap_2().max_h(rems(22.)).overflow_y_scroll().children(lines.clone()))
                        .children(self.error.clone())
                        .child(actions),
                )
                .into_any_element();
        }
        let mut body = v_flex().gap_3();
        if let Some(t) = &self.template {
            if let Some(meta) = &t.template.metadata {
                body = body.child(meta.description.clone())
            }
            if !t.template.parameters.is_empty() {
                body = body
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("Separate values with commas or use 1..5, arange(1,5) or linspace(1,5,3)."),
                    )
                    .child(self.editor.render(cx))
            }
        }
        if let Some(t) = &self.template {
            for (i, (file, input)) in t.template.files.iter().zip(&self.files).enumerate() {
                let input = input.clone();
                let label = file.metadata.as_ref().map_or("File", |m| &m.label).to_owned();
                body = body.child(label).child(h_flex().gap_2().child(div().flex_1().child(Input::new(&input))).child(
                    Button::new(("file", i)).label("Choose").on_click(move |_, window, cx| {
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
                ));
            }
        }
        body = body
            .child(Input::new(&self.label))
            .child(Input::new(&self.description))
            .child(Checkbox::new("automatic").label("Continue Automatically").checked(self.automatic).on_click(cx.listener(
                |this, checked, _, cx| {
                    this.automatic = *checked;
                    cx.notify()
                },
            )))
            .child(
                Button::new("create")
                    .primary()
                    .disabled(self.busy)
                    .label(if self.template.is_some() && self.automatic { "Start New Cycle" } else { "Create Cycle" })
                    .on_click(cx.listener(|this, _, w, cx| this.submit(None, w, cx))),
            );
        if let Some(active) = &self.active {
            body = body.child("Append to Active Cycle").child(div().h_48().child(active.clone()));
        }
        div()
            .id("cycle-form")
            .max_h(rems(30.))
            .overflow_y_scroll()
            .child(body.children(self.error.clone().map(|e| div().text_color(cx.theme().danger).child(e))))
            .into_any_element()
    }
}

async fn submit(
    host: crate::connection::host::Session, metadata: Metadata, automatic: bool, target: Option<String>,
    selections: Vec<api::RegisteredSelection>, origins: Vec<dokime_sdk::Origin>,
) -> Result<String, Status> {
    let client = host.client();
    if let Some(id) = target {
        let plan = api::SelectionPlan {
            cycle_id: id.clone(),
            selections,
            max_cases: 1000,
            ..Default::default()
        };
        let cases = client
            .cases
            .create_with(
                plan,
                false,
                api::CasesCreateOptions {
                    context: context(&host)?,
                    ..Default::default()
                },
            )
            .await?
            .cases;
        if cases.is_empty() {
            return Err(Status::invalid_argument("No cases matched the selection."));
        }
        let mut executions = vec![];
        for case in cases {
            executions.push(api::ExecutionBinding {
                case_id: case.case_id,
                execution_id: harmos::client::request_id()?,
            })
        }
        client
            .executions
            .create_with(
                id.clone(),
                executions,
                api::ExecutionsCreateOptions {
                    context: context(&host)?,
                    ..Default::default()
                },
            )
            .await?;
        return Ok(id);
    }
    let created = client
        .cycles
        .create_with(
            origins,
            metadata,
            automatic,
            "",
            api::CyclesCreateOptions {
                context: context(&host)?,
                ..Default::default()
            },
        )
        .await?;
    created.cycle.map(|c| c.cycle_id).ok_or_else(|| Status::internal("Missing cycle."))
}
