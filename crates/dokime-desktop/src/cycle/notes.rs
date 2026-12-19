// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;
use component::input::{Textarea, TextareaState};
use dokime_sdk::{
    AnnotationOwner, AnnotationOwnerOwner, ExecutionNoteOwner, NoteWritable, OperatorNote, PlannedCaseNoteOwner,
    annotation_owner_owner::Kind,
};

pub(super) struct Notes {
    session: Entity<Session>,
    owner: AnnotationOwner,
    notes: Entity<Projection<Vec<OperatorNote>>>,
    draft: Option<Entity<TextareaState>>,
    edit: Option<OperatorNote>,
    preview: bool,
    saving: bool,
    error: Option<String>,
}

impl Notes {
    pub fn new(session: Entity<Session>, cycle_id: String, case_id: String, id: Option<String>, cx: &mut Context<Self>) -> Self {
        let kind = match id {
            Some(execution_id) => Kind::Execution(ExecutionNoteOwner { cycle_id, execution_id }),
            None => Kind::PlannedCase(PlannedCaseNoteOwner { cycle_id, case_id }),
        };
        let owner = AnnotationOwner {
            owner: Some(AnnotationOwnerOwner { kind: Some(kind) }),
        };
        let selection = api::AnnotationSelection {
            owner: Some(owner.clone()),
            include_context: true,
        };
        let notes = Projection::load(
            &session,
            &[Change::Runtime],
            move |h| {
                let selection = selection.clone();
                async move {
                    let mut query = api::EvidenceNotesListOptions {
                        context: data::options(&h)?,
                        ..Default::default()
                    };
                    let mut notes = vec![];
                    loop {
                        let page = h.client().evidence.notes.list_with(selection.clone(), query.clone()).await?;
                        notes.extend(page.notes);
                        if page.next_page_token.is_empty() {
                            return Ok(notes);
                        }
                        query.at = page.resolved_at;
                        query.page = Some(api::PageRequest {
                            page_token: page.next_page_token,
                            ..Default::default()
                        })
                    }
                }
            },
            cx,
        );
        cx.observe(&notes, |_, _, cx| cx.notify()).detach();
        Self {
            session,
            owner,
            notes,
            draft: None,
            edit: None,
            preview: false,
            saving: false,
            error: None,
        }
    }

    fn open(&mut self, note: Option<OperatorNote>, w: &mut Window, cx: &mut Context<Self>) {
        let text = note.as_ref().map(|n| n.message.clone()).unwrap_or_default();
        self.draft = Some(cx.new(|cx| TextareaState::new(w, cx).default_value(text)));
        self.edit = note;
        self.preview = false;
        self.error = None;
        cx.notify()
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(h) = self.session.read(cx).client.clone() else { return };
        let Some(draft) = &self.draft else { return };
        let message = draft.read(cx).value().trim().to_owned();
        if self.saving || message.is_empty() || self.edit.as_ref().is_some_and(|n| n.message == message) {
            return;
        }
        let owner = self.owner.clone();
        let edit = self.edit.clone();
        self.saving = true;
        cx.notify();
        client::unary(
            cx,
            async move {
                let notes = &h.client().evidence.notes;
                let context = data::options(&h)?;
                let value = NoteWritable { message };
                if let Some(n) = edit {
                    let current = notes
                        .get_with(
                            &n.note_id,
                            api::EvidenceNotesGetOptions {
                                context: context.clone(),
                                ..Default::default()
                            },
                        )
                        .await?;
                    if current.value.is_none_or(|v| v.message != n.message) {
                        return Err(Status::aborted("This note changed. Reopen it to edit the latest version."));
                    }
                    notes
                        .set_with(n.note_id, value, current.revision, api::EvidenceNotesSetOptions { context, ..Default::default() })
                        .await?;
                } else {
                    notes.create_with(owner, value, api::EvidenceNotesCreateOptions { context, ..Default::default() }).await?;
                }
                Ok(())
            },
            |this, result, cx| {
                this.saving = false;
                match result {
                    Ok(()) => {
                        this.draft = None;
                        this.error = None;
                        this.session.update(cx, |s, cx| s.invalidate(Change::Runtime, cx))
                    }
                    Err(e) => this.error = Some(e.message().into()),
                }
                cx.notify()
            },
        )
        .detach()
    }
}

impl Render for Notes {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = v_flex().gap_3();
        let state = self.notes.read(cx);
        if let Some(e) = self.error.clone().or_else(|| state.error.as_ref().map(|e| e.message().to_owned())) {
            body = body.child(div().text_color(cx.theme().danger).child(e))
        }
        for note in state.value.iter().flatten() {
            let note = note.clone();
            body = body.child(
                h_flex()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(components::markdown(SharedString::from(note.note_id.clone()), note.message.clone())),
                    )
                    .child(
                        Button::new(SharedString::from(format!("edit-{}", note.note_id)))
                            .label("Edit")
                            .small()
                            .ghost()
                            .disabled(self.draft.is_some())
                            .on_click(cx.listener(move |this, _, w, cx| this.open(Some(note.clone()), w, cx))),
                    ),
            );
        }
        if let Some(input) = &self.draft {
            body = if self.preview {
                body.child(components::markdown("preview", input.read(cx).value()))
            } else {
                body.child(Textarea::new(input).h(rems(7.)).disabled(self.saving))
            };
            body = body.child(
                h_flex()
                    .gap_2()
                    .child(Button::new("preview-note").small().label(if self.preview { "Code" } else { "Preview" }).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.preview = !this.preview;
                            cx.notify()
                        },
                    )))
                    .child(Button::new("cancel-note").small().label("Cancel").disabled(self.saving).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.draft = None;
                            this.error = None;
                            cx.notify()
                        },
                    )))
                    .child(
                        Button::new("save-note")
                            .small()
                            .primary()
                            .label("Save Note")
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    ),
            );
        } else {
            body =
                body.child(Button::new("new-note").small().label("Add Note").on_click(cx.listener(|this, _, w, cx| this.open(None, w, cx))))
        }
        components::Section {
            title: "Operator Notes".into(),
            subtitle: "Observations and context for this case.".into(),
            actions: vec![],
            body: components::card(body, cx).into_any_element(),
        }
        .render(cx)
    }
}
