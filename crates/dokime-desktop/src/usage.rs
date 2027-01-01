// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Usage statistics the user may choose to share: the question, what counts as use, and sending it.
//! `harmos-usage` holds the complete list of what can be sent. Nothing is counted, written or sent
//! before the user agrees, and a build without a server address never asks.

use crate::{paths::ApplicationPaths, settings_page::Settings};
use component::{
    ActiveTheme, Icon, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};
use dokime_runtime::policy::Policy;
use gpui_kit::{assets::IconName, *};
use harmos_usage::{App as Product, Config, Day, Usage};
use std::{cell::Cell, rc::Rc, time::Duration};

/// The last day anything is collected; the question states it.
const UNTIL: &str = "2027-03-31";
const UNTIL_TEXT: &str = "31 March 2027";
/// [`UNTIL`] and the 90 days the server keeps a day's entry.
const DELETED_TEXT: &str = "30 June 2027";

const NO_SERVER: &str = "This version has no server to send statistics to, so nothing is collected.";
pub(crate) const SUMMARY: &str = "Off unless you turn it on. Sends how often Dokime is used, never what you test.";
pub(crate) const DETAILS: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/blob/main/docs/reference/usage-statistics.md");

/// This app's usage reports. What was sent can be deleted even when sharing is no longer possible.
#[derive(Clone)]
pub(crate) struct Statistics {
    /// None without a server.
    pub(crate) usage: Option<Usage>,
    /// Why the user cannot turn sharing on.
    unavailable: Option<&'static str>,
    /// When the user last turned sharing on, or this session began with it on, in Unix seconds.
    pub(crate) since: Rc<Cell<Option<i64>>>,
    /// Whether Dokime ran here before: the first start is for getting to know it, so the question waits.
    pub(crate) returning: bool,
}

impl Statistics {
    pub fn new(paths: &ApplicationPaths) -> Self {
        let address = std::env::var("DOKIME_USAGE_SERVER").ok();
        // A Development Build Reports Only to a Server Named at Run Time.
        let built = option_env!("DOKIME_USAGE_SERVER").filter(|_| !cfg!(debug_assertions)).map(str::to_owned);
        let until = UNTIL.parse().expect("end date");
        Self::open(paths, address.or(built), Policy::enforced().allows_usage_statistics(), until)
    }

    pub(crate) fn open(paths: &ApplicationPaths, address: Option<String>, allowed: bool, until: Day) -> Self {
        let usage = address.filter(|address| trusted(address)).map(|endpoint| {
            Usage::new(Config {
                app: Product::Dokime,
                version: env!("CARGO_PKG_VERSION").parse().expect("package version"),
                until,
                endpoint,
                state: paths.root.join("usage.json"),
                post: Box::new(post),
            })
        });
        let unavailable = if !allowed {
            Some("Turned off by your organization.")
        } else if usage.is_none() {
            Some(NO_SERVER)
        } else if Day::today() > until {
            Some("The collection has ended. Nothing is collected any more.")
        } else {
            None
        };
        Self {
            usage,
            unavailable,
            since: Default::default(),
            returning: paths.root.join("settings.toml").exists(),
        }
    }

    pub fn unavailable(&self) -> Option<&'static str> {
        self.unavailable
    }

    pub fn share(&self, choice: Option<bool>) {
        if let Some(usage) = &self.usage {
            let on = choice == Some(true) && self.unavailable.is_none();
            usage.share(on);
            self.since.set(on.then(|| time::OffsetDateTime::now_utc().unix_timestamp()));
        }
    }

    pub fn input(&self) {
        if let Some(usage) = &self.usage {
            usage.input();
        }
    }

    pub fn save(&self) {
        if let Some(usage) = &self.usage {
            usage.save();
        }
    }

    /// Asks the server to delete what was shared.
    pub fn delete(&self) -> impl Future<Output = Result<(), String>> + Send + use<> {
        let usage = self.usage.clone();
        async move {
            let usage = usage.ok_or(NO_SERVER)?;
            tokio::task::spawn_blocking(move || usage.delete()).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())
        }
    }

    /// An invisible element that notes the mouse anywhere in the window, over dialogs too.
    pub fn pointer(&self) -> impl IntoElement + use<> {
        let statistics = self.clone();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let (moved, pressed, scrolled) = (statistics.clone(), statistics.clone(), statistics);
                window.on_mouse_event(move |_: &MouseMoveEvent, phase, _, _| noted(&moved, phase));
                window.on_mouse_event(move |_: &MouseDownEvent, phase, _, _| noted(&pressed, phase));
                window.on_mouse_event(move |_: &ScrollEvent, phase, _, _| noted(&scrolled, phase));
            },
        )
        .absolute()
        .size_0()
    }
}

fn noted(statistics: &Statistics, phase: DispatchPhase) {
    if phase == DispatchPhase::Capture {
        statistics.input();
    }
}

/// HTTPS, or a server on this machine for development.
fn trusted(address: &str) -> bool {
    url::Url::parse(address).is_ok_and(|url| {
        let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
        url.scheme() == "https" || url.scheme() == "http" && local
    })
}

/// One request without a User-Agent, cookies or redirects.
fn post(address: &str, body: Vec<u8>) -> Result<(), String> {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let send = || {
        reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(20))
            .build()?
            .post(address)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body)
            .send()
    };
    let response = send().map_err(|error| error.without_url().to_string())?;
    if response.status().is_success() { Ok(()) } else { Err(format!("The server answered {}.", response.status())) }
}

/// Explains what is shared and asks for it. Both answers look alike, no key accepts, and leaving the
/// dialog in any other way is a No.
pub(crate) fn ask(settings: Entity<Settings>, window: &mut Window, cx: &mut App) {
    settings.update(cx, |settings, cx| settings.save(|p| p.usage_statistics = Some(false), cx));
    window.open_dialog(cx, move |dialog, window, cx| {
        let height = crate::settings_page::control_height(cx);
        let settings = settings.clone();
        let buttons = h_flex()
            .w_full()
            .gap_2()
            .child(Button::new("usage-details").ghost().min_h(height).label("Privacy Details").on_click(|_, _, cx| cx.open_url(DETAILS)))
            .child(div().flex_1())
            .child(Button::new("usage-decline").outline().min_h(height).label("Don't Share").on_click(|_, w, cx| w.close_dialog(cx)))
            .child(Button::new("usage-accept").outline().min_h(height).label("Share Statistics").on_click(move |_, window, cx| {
                window.close_dialog(cx);
                settings.update(cx, |settings, cx| settings.save(|p| p.usage_statistics = Some(true), cx));
            }));
        dialog
            .centered()
            .title("Share Usage Statistics?")
            .width(crate::components::dialog::width(34., window))
            .child(question(cx))
            .footer(buttons)
            .on_ok(|_, _, _| false)
    });
}

fn question(cx: &App) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    let part = |icon: IconName, title: &'static str, lines: Vec<SharedString>| {
        let lines = lines.into_iter().map(|line| div().text_color(muted).child(line));
        h_flex()
            .items_start()
            .gap_3()
            .child(Icon::new(icon).small().mt_1().flex_shrink_0().text_color(muted))
            .child(v_flex().flex_1().min_w_0().gap_0p5().child(div().font_weight(FontWeight::SEMIBOLD).child(title)).children(lines))
    };
    v_flex()
        .gap_4()
        .child("This helps Stokker Technologies see whether Dokime is useful and whether people keep using it. Dokime works the same either way.")
        .child(part(
            IconName::CircleCheck,
            "Only the Minimum",
            vec![
                "The days you use Dokime, and roughly how long".into(),
                "How many test runs you complete".into(),
                "Dokime's version, and a random number for this installation".into(),
            ],
        ))
        .child(part(IconName::EyeOff, "Never Your Work", vec!["No tests, results, files, names or details of your computer".into()]))
        .child(part(
            IconName::Calendar,
            "Only for a Limited Time",
            vec![
                format!("Collection ends by itself on {UNTIL_TEXT}.").into(),
                format!("Everything is deleted by {DELETED_TEXT} at the latest.").into(),
            ],
        ))
        .child(div().text_color(muted).child("You can turn this off or delete your data at any time in Settings > Privacy."))
}

#[cfg(test)]
mod tests {
    use super::{ApplicationPaths, Statistics};

    #[test]
    fn a_policy_an_end_date_or_no_server_rules_it_out() {
        let dir = tempfile::tempdir().unwrap();
        let open = |address: &str, allowed, until: &str| {
            Statistics::open(&ApplicationPaths::new(dir.path()), Some(address.into()), allowed, until.parse().unwrap())
                .unavailable()
                .is_none()
        };
        assert!(open("https://usage.example.com", true, "2099-12-31"));
        assert!(!open("https://usage.example.com", false, "2099-12-31"));
        assert!(!open("https://usage.example.com", true, "2026-12-31"));
        for address in ["http://usage.example.com", "file:///tmp/usage", ""] {
            assert!(!open(address, true, "2099-12-31"), "{address}");
        }
    }
}
