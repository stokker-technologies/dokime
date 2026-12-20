// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;
use component::input::{InputEvent, Textarea, TextareaState};
use dokime_sdk::{
    AnnotationOwner, AnnotationOwnerOwner, ExecutionNoteOwner, NoteWritable, OperatorNote, PlannedCaseNoteOwner,
    annotation_owner_owner::Kind,
};

pub(super) struct Notes {
    session: Entity<Session>,
    owner: AnnotationOwner,
    notes: Entity<Projection<Vec<OperatorNote>>>,
    draft: Option<Editor>,
    /// Set once the execution ends or the cycle is sealed: notes are then shown, never edited.
    read_only: bool,
    edit: Option<Editor>,
}

struct Editor {
    input: Entity<TextareaState>,
    note: Option<OperatorNote>,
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
                            notes.sort_by_key(|n| n.created_at.map(|t| (t.seconds, t.nanos)));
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
            read_only: false,
        }
    }

    pub(super) fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        if self.read_only != read_only {
            self.read_only = read_only;
            self.edit = None;
            cx.notify();
        }
    }

    fn editor(note: Option<OperatorNote>, w: &mut Window, cx: &mut Context<Self>) -> Editor {
        let editing = note.is_some();
        let input = cx.new(|cx| {
            TextareaState::new(w, cx)
                .auto_grow(1, 6)
                .submit_on_enter(true)
                .placeholder(if editing { "Edit Note" } else { "Add a Note" })
                .default_value(note.as_ref().map(|n| n.message.clone()).unwrap_or_default())
        });
        cx.subscribe_in(&input, w, move |this, _, event: &InputEvent, w, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { shift: false, .. } => this.save(editing, w, cx),
            _ => {}
        })
        .detach();
        if editing {
            input.update(cx, |i, cx| i.focus(w, cx));
        }
        Editor { input, note, saving: false, error: None }
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.edit.as_ref().is_some_and(|e| !e.saving) {
            self.edit = None;
            cx.notify()
        }
    }

    fn save(&mut self, editing: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(h) = self.session.read(cx).client.clone() else { return };
        let Some(editor) = (if editing { &mut self.edit } else { &mut self.draft }) else { return };
        let message = editor.input.read(cx).value().trim().to_owned();
        if editor.saving || message.is_empty() {
            return;
        }
        if editor.note.as_ref().is_some_and(|n| n.message == message) {
            return self.cancel(cx);
        }
        editor.input.update(cx, |i, cx| i.focus(w, cx));
        let window = w.window_handle();
        let owner = self.owner.clone();
        let edit = editor.note.clone();
        editor.saving = true;
        editor.error = None;
        cx.notify();
        client::unary(
            cx,
            async move {
                let notes = &h.client().evidence.notes;
                let context = data::options(&h)?;
                let value = NoteWritable { message };
                if let Some(mut n) = edit {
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
                        return Err(Status::aborted("Note changed"));
                    }
                    n.message.clone_from(&value.message);
                    notes
                        .set_with(&n.note_id, value, current.revision, api::EvidenceNotesSetOptions { context, ..Default::default() })
                        .await?;
                    Ok(Some(n))
                } else {
                    Ok(notes.create_with(owner, value, api::EvidenceNotesCreateOptions { context, ..Default::default() }).await?.note)
                }
            },
            move |this, result, cx| {
                let editor = if editing { &mut this.edit } else { &mut this.draft };
                let editor = editor.as_mut().unwrap();
                editor.saving = false;
                match result {
                    Ok(saved) => {
                        if let Some(note) = saved {
                            this.notes.update(cx, |state, _| {
                                let notes = state.value.get_or_insert_default();
                                if let Some(row) = notes.iter_mut().find(|n| n.note_id == note.note_id) {
                                    *row = note;
                                } else {
                                    notes.push(note);
                                }
                            });
                        }
                        if editing {
                            this.edit = None;
                        } else {
                            let _ = window.update(cx, |_, w, cx| editor.input.update(cx, |i, cx| i.set_value("", w, cx)));
                        }
                        this.session.update(cx, |s, cx| s.invalidate(Change::Runtime, cx))
                    }
                    Err(e) => {
                        editor.error = Some(if e.message().contains("Is Closed or Sealed") {
                            "This execution is closed. Add notes to an open execution.".into()
                        } else if e.code() == tonic::Code::Aborted {
                            "This note changed. Reopen it to edit the latest version.".into()
                        } else {
                            "Could not save the note. Try again.".into()
                        })
                    }
                }
                cx.notify()
            },
        )
        .detach()
    }

    fn form(editor: &Editor, cx: &Context<Self>) -> impl IntoElement + use<> {
        let editing = editor.note.is_some();
        let empty = editor.input.read(cx).value().trim().is_empty();
        let row = h_flex()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(editing, |d| {
                        d.capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                            if event.keystroke.key == "escape" {
                                cx.stop_propagation();
                                this.cancel(cx)
                            }
                        }))
                    })
                    .child(Textarea::new(&editor.input).min_h(crate::settings_page::control_height(cx)).readonly(editor.saving)),
            )
            .when(editing, |row| {
                row.child(
                    Button::new("cancel-note")
                        .h(crate::settings_page::control_height(cx))
                        .icon(IconName::X)
                        .label("Cancel")
                        .disabled(editor.saving)
                        .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                )
            })
            .child(
                Button::new(if editing { "save-edit" } else { "save-note" })
                    .h(crate::settings_page::control_height(cx))
                    .primary()
                    .icon(IconName::Check)
                    .label("Save")
                    .disabled(editor.saving || empty)
                    .on_click(cx.listener(move |this, _, w, cx| this.save(editing, w, cx))),
            );
        v_flex().gap_1().child(row).children(
            editor
                .error
                .clone()
                .map(|e| div().id("note-error").aria_label(e.clone()).test_support().text_color(cx.theme().danger).child(e)),
        )
    }
}

impl Render for Notes {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let read_only = self.read_only;
        if !read_only {
            self.draft.get_or_insert_with(|| Self::editor(None, w, cx));
        }
        let mut body = v_flex().gap_3();
        let state = self.notes.read(cx);
        if state.error.is_some() {
            body = body.child(div().text_color(cx.theme().danger).child("Could not load notes."))
        }

        for note in state.value.iter().flatten() {
            let mut row = v_flex().gap_1();
            if let Some(stamp) = crate::document::note_heading(note) {
                row = row.child(
                    h_flex().w_full().gap_2().text_sm().text_color(cx.theme().muted_foreground).child(
                        div()
                            .id("note-time")
                            .aria_label(stamp.clone())
                            .test_support()
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(stamp),
                    ),
                );
            }
            if let Some(edit) = self.edit.as_ref().filter(|e| e.note.as_ref().is_some_and(|n| n.note_id == note.note_id)) {
                row = row.child(Self::form(edit, cx));
            } else {
                let note = note.clone();
                row = row.child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(components::markdown(SharedString::from(note.note_id.clone()), note.message.clone())),
                        )
                        .when(!read_only, |row| {
                            row.child(
                                Button::new("edit-note")
                                    .flex_none()
                                    .size(crate::settings_page::control_height(cx))
                                    .ghost()
                                    .icon(IconName::Pencil)
                                    .tooltip("Edit Note")
                                    .disabled(self.edit.is_some())
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.edit = Some(Self::editor(Some(note.clone()), w, cx));
                                        cx.notify()
                                    })),
                            )
                        }),
                );
            }
            body =
                body.child(div().id(SharedString::from(note.note_id.clone())).aria_label(note.message.clone()).test_support().child(row));
        }
        if let Some(draft) = self.draft.as_ref().filter(|_| !read_only) {
            body = body.child(Self::form(draft, cx));
        }
        components::Section {
            title: "Operator Notes".into(),
            subtitle: "Observations and context for this case.".into(),
            actions: vec![],
            body: body.into_any_element(),
        }
        .render(cx)
    }
}
