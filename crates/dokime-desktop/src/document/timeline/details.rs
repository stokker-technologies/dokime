// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! One record in full: when and where it was taken, and its fields beside those of the previous
//! record of its type. Up and Down step through the timeline's rows without closing it.

use super::{Entry, Timeline, context, level};
use crate::{
    client,
    components::{Cell, Column, CompactTable, Copyable, Row, Width, detail_width, whole_quantity},
    connection::host,
};
use dokime_client_internal as api;
use dokime_presentation::{quantity::Quantity, records};
use gpui_kit::{
    base::{SelectableText, TestSupportExt, TestTextExt, actions::Cancel},
    component::{
        ActiveTheme, Disableable, IconName, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        clipboard::Clipboard,
        h_flex,
        scroll::ScrollableElement,
        v_flex,
    },
    prelude::FluentBuilder,
    *,
};
use std::{
    collections::HashMap,
    sync::{Arc, atomic::Ordering},
};

/// The dialog component's own padding.
const DIALOG_PADDING: Pixels = px(16.);

/// The execution a record belongs to, as read when its first record was opened.
#[derive(Default)]
struct Execution {
    detail: Option<api::ExecutionDetail>,
    steps: Vec<api::ExecutionStep>,
    /// The step of the record it was read for.
    read_for: Option<String>,
}

async fn execution(host: host::Session, id: String, step: Option<String>) -> Result<Execution, tonic::Status> {
    let executions = &host.client().executions;
    let detail = executions.get_with(
        &id,
        api::ExecutionsGetOptions {
            context: context(&host)?,
            ..Default::default()
        },
    );
    let steps = executions.steps_with(
        &id,
        api::ExecutionsStepsOptions {
            context: context(&host)?,
            ..Default::default()
        },
    );
    let (detail, steps) = tokio::try_join!(detail, steps)?;
    Ok(Execution {
        detail: detail.execution,
        steps: steps.steps,
        read_for: step,
    })
}

struct Details {
    timeline: WeakEntity<Timeline>,
    focus: FocusHandle,
    index: usize,
    entry: Arc<Entry>,
    shown: records::Details,
    executions: HashMap<String, Execution>,
    load: Option<Task<()>>,
}

pub(super) fn open(index: usize, entry: Arc<Entry>, timeline: WeakEntity<Timeline>, window: &mut Window, cx: &mut App) {
    _ = timeline.update(cx, |t, _| t.dialog = true);
    let view = cx.new(|cx| {
        let mut details = Details {
            timeline: timeline.clone(),
            focus: cx.focus_handle(),
            index,
            shown: place(&entry, None),
            entry,
            executions: HashMap::new(),
            load: None,
        };
        details.load(cx);
        details
    });
    let focus = view.read(cx).focus.clone();
    window.open_dialog(cx, move |dialog, w, _| {
        let timeline = timeline.clone();
        // Kept at the top rather than centered, so the buttons stay put between records.
        dialog.width(detail_width(w)).close_button(false).child(view.clone()).on_close(move |_, _, cx| {
            _ = timeline.update(cx, |timeline, cx| {
                timeline.dialog = false;
                cx.notify()
            });
        })
    });
    window.focus(&focus, cx);
}

fn place(entry: &Entry, execution: Option<&Execution>) -> records::Details {
    let previous = entry.previous.upgrade();
    let payload = entry.payload();
    let before = previous.as_ref().and_then(|p| p.payload());
    let source = records::Decoded {
        record: &entry.record,
        schema: entry.schema(),
        payload: payload.as_ref(),
    };
    records::details(
        &source,
        &records::Place {
            previous: previous.as_ref().map(|p| records::Decoded {
                record: &p.record,
                schema: p.schema(),
                payload: before.as_ref(),
            }),
            number: entry.number,
            count: entry.count.load(Ordering::Relaxed),
            execution: execution.and_then(|e| e.detail.as_ref()),
            steps: execution.map_or(&[], |e| &e.steps),
            offset: entry.offset(),
        },
    )
}

impl Details {
    /// Finds the record's row again after the timeline moved or reloaded its rows.
    fn sync(&mut self, cx: &App) {
        let Some(timeline) = self.timeline.upgrade() else { return };
        let rows = &timeline.read(cx).rows;
        if rows.get(self.index).is_some_and(|row| Arc::ptr_eq(row, &self.entry)) {
            return;
        }
        if let Some(index) = rows.iter().position(|row| row.record.record_id == self.entry.record.record_id) {
            self.index = index;
            self.entry = rows[index].clone();
        }
    }

    /// The row `by` places further down the timeline.
    fn neighbour(&self, by: isize, cx: &App) -> Option<(usize, Arc<Entry>)> {
        let timeline = self.timeline.upgrade()?;
        let rows = &timeline.read(cx).rows;
        rows.get(self.index).filter(|row| Arc::ptr_eq(row, &self.entry))?;
        let index = self.index.checked_add_signed(by)?;
        Some((index, rows.get(index)?.clone()))
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        self.sync(cx);
        if let Some((index, entry)) = self.neighbour(by, cx) {
            self.index = index;
            self.entry = entry;
            self.shown = place(&self.entry, self.known());
            self.load(cx);
            cx.notify();
        }
    }

    fn known(&self) -> Option<&Execution> {
        self.executions.get(self.entry.execution()?)
    }

    /// Reads the record's execution, unless an earlier record already did.
    fn load(&mut self, cx: &mut Context<Self>) {
        self.load = None;
        let Some(timeline) = self.timeline.upgrade() else { return };
        let Some(id) = self.entry.execution().cloned() else { return };
        let step = self.entry.record.scope.as_ref().and_then(|s| s.step_id.clone());
        // A step can start after the execution was read; read it again then, but once per step.
        let covers = |e: &Execution| {
            step.is_none() || e.read_for == step || e.steps.iter().any(|s| Some(&s.step_id) == step.as_ref() && s.started_at.is_some())
        };
        if self.known().is_some_and(covers) {
            return;
        }
        let Some(host) = timeline.read(cx).host.clone() else { return };
        self.load = Some(client::unary(cx, execution(host, id.clone(), step), move |this: &mut Self, result, cx| {
            let Ok(execution) = result else { return };
            this.shown = place(&this.entry, Some(&execution));
            this.executions.insert(id, execution);
            cx.notify();
        }));
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let step = |id: &'static str, icon: IconName, label: &'static str, by: isize, cx: &mut Context<Self>| {
            Button::new(id)
                .ghost()
                .small()
                .icon(icon)
                .tooltip(label)
                .accessibility_label(label)
                .disabled(self.neighbour(by, cx).is_none())
                .on_click(cx.listener(move |this, _, _, cx| this.step(by, cx)))
        };
        let newer = step("newer-record", IconName::ChevronUp, "Newer Record (Up)", -1, cx);
        let older = step("older-record", IconName::ChevronDown, "Older Record (Down)", 1, cx);
        let entry = self.entry.clone();
        h_flex()
            .w_full()
            .gap_2()
            .child(level(&entry, cx).flex_none().text_xs().font_weight(FontWeight::SEMIBOLD))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(entry.title.clone())
                    .test_text(entry.title.clone()),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap_1()
                    .child(newer)
                    .child(older)
                    .child(
                        // Named for its record: it stays checked for a moment, and only for the copied one.
                        Clipboard::new(SharedString::from(format!("copy-{}", entry.record.record_id)))
                            .small()
                            .tooltip("Copy as JSON")
                            .accessibility_label("Copy as JSON")
                            .value_fn(move |_, _| {
                                let payload = entry.payload();
                                records::json(&records::Decoded {
                                    record: &entry.record,
                                    schema: entry.schema(),
                                    payload: payload.as_ref(),
                                })
                                .into()
                            }),
                    )
                    .child(
                        // Closes as Escape does: `close_dialog` would skip the dialog's `on_close`.
                        Button::new("close")
                            .ghost()
                            .small()
                            .icon(IconName::Close)
                            .tooltip("Close (Escape)")
                            .accessibility_label("Close")
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx)),
                    ),
            )
    }

    fn facts(&self, columns: u16, cx: &App) -> Div {
        let muted = cx.theme().muted_foreground;
        div().grid().grid_cols(columns).gap_x_4().gap_y_1().children(self.shown.context.iter().map(|(label, value)| {
            let text = SharedString::from(value.to_string());
            Copyable {
                row: h_flex()
                    .id(*label)
                    .min_w_0()
                    .items_start()
                    .gap_2()
                    .child(div().flex_none().w(rems(6.25)).text_color(muted).child(*label))
                    .child(whole_quantity(value, cx).flex_1().test_text(text.clone())),
                id: (*label).into(),
                label: (*label).into(),
                figures: vec![],
                value: text,
            }
        }))
    }

    fn fields(&self, wide: bool, cx: &App) -> Stateful<Div> {
        let theme = cx.theme();
        let compared = self.shown.compared && wide;
        let mut columns = vec![
            Column {
                label: "Field".into(),
                width: Width::Part(0.3),
            },
            Column {
                label: "Value".into(),
                width: Width::Rest,
            },
        ];
        if compared {
            columns.push(Column {
                label: "Previous".into(),
                width: Width::Part(0.24),
            });
            columns.push(Column {
                label: "Change".into(),
                width: Width::Rems(6.),
            });
        }
        // Values wrap, so a long one is read in full.
        let value = |value: &Quantity| whole_quantity(value, cx).py_1().whitespace_normal();
        // Without the Previous column, a removed field has nothing to show.
        let rows = self.shown.fields.iter().filter(|f| compared || f.change != "Removed".into()).map(|field| {
            let label =
                v_flex().min_w_0().py_1().whitespace_normal().child(field.label.clone()).when(!field.description.is_empty(), |el| {
                    el.child(div().text_xs().text_color(theme.muted_foreground).child(field.description.clone()))
                });
            let text = SharedString::from(field.value.to_string());
            let current = value(&field.value)
                // In the last column, room for the row's copy icon.
                .when(!compared, |el| el.pr_6())
                .when(!field.change.is_empty(), |el| el.font_weight(FontWeight::SEMIBOLD))
                .test_text(text.clone());
            // Only the label and the value are named: a click on the row copies the value.
            let mut cells =
                vec![Cell::Named(label.into_any_element(), field.label.clone().into()), Cell::Named(current.into_any_element(), text)];
            if compared {
                let previous = value(&field.previous).text_color(theme.muted_foreground).test_text(field.previous.to_string());
                cells.push(Cell::Element(previous.into_any_element()));
                cells.push(Cell::Element(value(&field.change).test_text(field.change.to_string()).into_any_element()));
            }
            Row { cells, open: None }
        });
        CompactTable {
            id: "record-fields".into(),
            selected: None,
            columns,
            rows: rows.collect(),
        }
        .render(cx)
    }
}

impl Render for Details {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync(cx);
        let wide = detail_width(window) >= window.rem_size() * 36.;
        let muted = cx.theme().muted_foreground;
        let shown = &self.shown;
        let body = v_flex()
            // The dialog starts a tenth down the window; what is left below it is the record's.
            .max_h(window.viewport_size().height * 0.8 - window.rem_size() * 4.)
            .overflow_y_scrollbar()
            // Each record starts at its top, wherever the last one was scrolled to.
            .id(SharedString::from(self.entry.record.record_id.clone()))
            .pr(DIALOG_PADDING)
            .gap_4()
            .when(!shown.description.is_empty(), |el| {
                el.child(div().text_color(muted).whitespace_normal().child(shown.description.clone()))
            })
            .when(!shown.message.is_empty(), |el| {
                el.child(div().whitespace_normal().child(SelectableText::new("record-message", shown.message.clone())))
            })
            .child(self.facts(if wide { 2 } else { 1 }, cx))
            .when(!shown.fields.is_empty(), |el| el.child(self.fields(wide, cx)));
        v_flex()
            .id("record-details")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let by = match event.keystroke.key.as_str() {
                    "up" => -1,
                    "down" => 1,
                    _ => return,
                };
                this.step(by, cx);
                cx.stop_propagation();
            }))
            .gap_3()
            .text_sm()
            .child(self.header(cx))
            // The scrollbar sits in the dialog's padding, so the body is as wide as the header.
            .child(div().mr(-DIALOG_PADDING).child(body))
            .test_support()
            .aria_label("Record Details")
    }
}
