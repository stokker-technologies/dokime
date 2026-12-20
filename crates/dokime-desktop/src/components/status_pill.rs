// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::{
    ActiveTheme, Sizable,
    tag::{Tag, TagVariant},
};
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

/// The icon a status shows beside its name.
pub fn status_icon(status: Status) -> IconName {
    match status.tone() {
        Tone::Success => IconName::CircleCheck,
        Tone::Failure => IconName::CircleX,
        Tone::Active => IconName::CirclePlay,
        Tone::Warning => IconName::CircleStop,
        Tone::Neutral => IconName::Circle,
    }
}

/// A status as a small coloured pill.
pub fn status_pill(status: Status) -> Tag {
    let variant = match status.tone() {
        Tone::Neutral => TagVariant::Secondary,
        Tone::Active => TagVariant::Info,
        Tone::Success => TagVariant::Success,
        Tone::Warning => TagVariant::Warning,
        Tone::Failure => TagVariant::Danger,
    };
    Tag::new().with_variant(variant).rounded_full().small().child(status.label())
}
