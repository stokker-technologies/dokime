// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use std::time::{Duration, Instant};

use dokime_plots::{Plot, Xy};
use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    slider::{Slider, SliderEvent, SliderState},
};
use gpui_kit::{AppContext, Context, Entity, IntoElement, ParentElement, Styled, Task, Window, assets::IconName, div};

use super::PlotView;

const SPEEDS: [u32; 6] = [1, 2, 5, 10, 60, 600];

#[derive(Default)]
pub(super) struct Playback {
    pub(super) held: Option<Plot>,
    slider: Option<Entity<SliderState>>,
    speed: usize,
    clock: Option<(Instant, f64)>,
    timer: Option<Task<()>>,
}

fn samples(xy: &Xy) -> usize {
    xy.y.iter().map(|t| t.x.len().min(t.y.len())).max().unwrap_or(0)
}

fn time(xy: &Xy, index: usize) -> f64 {
    xy.times.get(index).copied().unwrap_or(index as f64)
}

fn reached(xy: &Xy, seconds: f64) -> usize {
    if xy.times.is_empty() { seconds as usize } else { xy.times.partition_point(|&t| t <= seconds).saturating_sub(1) }
}

impl PlotView {
    fn seek(&mut self, index: usize, commit: bool, cx: &mut Context<Self>) {
        self.playback.clock = None;
        self.playback.timer = None;
        let Plot::Xy(xy) = self.playback.held.get_or_insert_with(|| self.plot.clone()) else { return };
        let last = samples(xy).saturating_sub(1);
        xy.shown_until = Some(index.min(last) + 1);
        if commit && index >= last {
            self.playback.held = None;
        }
        cx.notify();
    }

    fn play(&mut self, index: usize, cx: &mut Context<Self>) {
        self.seek(index, false, cx);
        let Some(Plot::Xy(xy)) = &self.playback.held else { return };
        self.playback.clock = Some((Instant::now(), time(xy, index)));
        self.playback.timer = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                if !matches!(this.update(cx, |this, cx| this.advance(cx)), Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn advance(&mut self, cx: &mut Context<Self>) -> bool {
        let Playback {
            held: Some(Plot::Xy(xy)),
            clock: Some((wall, start)),
            speed,
            ..
        } = &mut self.playback
        else {
            return false;
        };
        let next = reached(xy, *start + wall.elapsed().as_secs_f64() * f64::from(SPEEDS[*speed]));
        let count = samples(xy);
        let shown = next.saturating_add(1).min(count);
        if xy.shown_until != Some(shown) {
            xy.shown_until = Some(shown);
            cx.notify();
        }
        if shown == count {
            self.playback.clock = None;
        }
        shown < count
    }

    pub(super) fn controls(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let Plot::Xy(xy) = self.playback.held.as_ref().unwrap_or(&self.plot) else { return None };
        let count = samples(xy);
        let last = count.saturating_sub(1);
        let index = xy.shown_until.unwrap_or(count).saturating_sub(1).min(last);
        let label = if count == 0 {
            "No Samples".into()
        } else if xy.times.is_empty() {
            format!("Sample {}", index + 1)
        } else {
            format!("{:.3} [s]", time(xy, index))
        };
        let slider = self.playback.slider.get_or_insert_with(|| {
            let slider = cx.new(|_| SliderState::new());
            cx.subscribe(&slider, |this, _, event, cx| {
                let (value, commit) = match event {
                    SliderEvent::Change(v) => (v, false),
                    SliderEvent::Release(v) => (v, true),
                };
                this.seek(value.end() as usize, commit, cx);
            })
            .detach();
            slider
        });
        slider.update(cx, |state, cx| {
            let max = last.max(1) as f32;
            if state.max_value() != max {
                state.set_max(max, window, cx);
            }
            if state.value().end() != index as f32 {
                state.set_value(index as f32, window, cx);
            }
        });
        let playing = self.playback.clock.is_some();
        let disabled = count < 2;
        let button = |id: &'static str, label: &'static str, icon, disabled| {
            Button::new(id).small().ghost().icon(icon).tooltip(label).accessibility_label(label).disabled(disabled)
        };
        let toggle = if playing {
            button("play", "Pause", IconName::Pause, false).on_click(cx.listener(move |this, _, _, cx| this.seek(index, false, cx)))
        } else {
            button("play", "Play", IconName::Play, disabled)
                .on_click(cx.listener(move |this, _, _, cx| this.play(if index == last { 0 } else { index }, cx)))
        };
        let replay = button("replay", "Replay", IconName::RotateCcw, disabled).on_click(cx.listener(|this, _, _, cx| this.play(0, cx)));
        let latest = button("latest", "Latest", IconName::SkipForward, self.playback.held.is_none())
            .on_click(cx.listener(move |this, _, _, cx| this.seek(last, true, cx)));
        let speed = Button::new("speed")
            .small()
            .ghost()
            .disabled(disabled)
            .tooltip("Playback Speed")
            .label(format!("{}×", SPEEDS[self.playback.speed]))
            .on_click(cx.listener(|this, _, _, cx| {
                let p = &mut this.playback;
                if let Some((wall, start)) = &mut p.clock {
                    *start += wall.elapsed().as_secs_f64() * f64::from(SPEEDS[p.speed]);
                    *wall = Instant::now();
                }
                p.speed = (p.speed + 1) % SPEEDS.len();
                cx.notify();
            }));
        Some(
            div()
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_2()
                .flex_shrink_0()
                .text_xs()
                .text_color(super::hsla(self.theme.foreground))
                .children([toggle, replay, latest])
                .child(div().flex_1().min_w_0().child(Slider::new(slider).accessibility_label("Playback Position").disabled(disabled)))
                .child(
                    // A fixed, right-aligned width keeps the slider still while the sample number grows.
                    div()
                        .w(gpui_kit::rems(7.))
                        .flex_shrink_0()
                        .ml_1()
                        .text_right()
                        .font_family(cx.theme().mono_font_family.clone())
                        .child(label),
                )
                .child(speed),
        )
    }
}

#[test]
fn playback_uses_the_last_sample_reached() {
    let xy = Xy {
        times: vec![1., 1.1, 2., 2., 7.].into(),
        ..Default::default()
    };
    assert_eq!(reached(&xy, 1.9), 1);
    assert_eq!(reached(&xy, 2.), 3);
}
