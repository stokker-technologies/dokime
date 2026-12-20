// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::{ActiveTheme, h_flex};
use dokime_presentation::cycle::{Status, Tone};
use gpui_kit::{assets::IconName, *};

/// The colour a status reads in.
pub fn tone_color(tone: Tone, cx: &App) -> Hsla {
    let theme = cx.theme();
    match tone {
        Tone::Neutral => theme.muted_foreground,
        Tone::Active => theme.primary,
        Tone::Success => theme.success,
        Tone::Warning => theme.warning,
        Tone::Failure => theme.danger,
    }
}

/// The icon a status shows beside its name: one Lucide circle family, so every state reads apart
/// at a glance and none looks like a checkbox.
pub fn status_icon(status: Status) -> IconName {
    use Status::*;
    match status {
        Passed | Completed => IconName::CircleCheck,
        Failed | Errored => IconName::CircleX,
        Blocked => IconName::CircleSlash,
        Running | Finalizing => IconName::CirclePlay,
        Queued | Planned | Pending | NotEvaluated => IconName::CircleDashed,
        Stopped | Interrupted => IconName::CircleStop,
        Invalidated => IconName::CircleAlert,
        Skipped | NotRun => IconName::CircleMinus,
        Unavailable => IconName::CircleOff,
    }
}

/// A status as a small pill in its tone's colour on a faint tint of it, readable in both themes
/// and as wide as its text.
pub fn status_pill(status: Status, cx: &App) -> Div {
    tone_pill(status.label(), status.tone(), cx)
}

/// A label as a pill in `tone`'s colour, for states a [`Status`] doesn't name (Stopping, Paused).
pub fn tone_pill(label: impl Into<SharedString>, tone: Tone, cx: &App) -> Div {
    let color = tone_color(tone, cx);
    h_flex().child(
        div()
            .flex_none()
            .px_2()
            .rounded(cx.theme().radius)
            .text_center()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(color)
            .bg(color.opacity(0.14))
            .border_1()
            .border_color(color.opacity(0.4))
            .child(label.into()),
    )
}
