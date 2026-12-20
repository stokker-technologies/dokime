// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{
    Install, Key, Preferences, Release, Source, Version,
    policy::{self, PolicySource},
};
use crate::{client, paths::ApplicationPaths, settings_page::file};
use component::scroll::ScrollableElement as _;
use gpui_kit::{
    component::{
        WindowExt,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    *,
};
use std::time::Duration;

fn automatic_check(automatic: bool, development: bool) -> bool {
    automatic && !development
}

fn version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("package version")
}
fn source(feed: String) -> Result<Source, String> {
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../../../dokime-gui/src-tauri/tauri.conf.json")).map_err(|e| e.to_string())?;
    let key = Key::parse(config["plugins"]["updater"]["pubkey"].as_str().unwrap_or_default()).map_err(|e| e.to_string())?;
    Ok(Source {
        feed,
        key: Some(key),
        agent: concat!("Dokime/", env!("CARGO_PKG_VERSION")).into(),
    })
}

pub(crate) fn finish(paths: &ApplicationPaths, restart: bool) -> bool {
    let Ok(settings) = file::load(&paths.root) else { return false };
    if PolicySource::select(&settings.updates, policy::organization()).disabled {
        return false;
    }
    let install = Install::detect();
    let Some(staged) = install.pending(&paths.cache().join("updates"), &version()) else { return false };
    if install.helper_running(&staged) {
        return true;
    }
    match install.finish(&staged, restart, "Dokime") {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(%error,"Apply update");
            false
        }
    }
}

pub(crate) struct Updates {
    paths: ApplicationPaths,
    pub policy: PolicySource,
    pub badge: Option<&'static str>,
    pub ready: bool,
    pub restart: bool,
    pub waiting: bool,
    busy: bool,
    message: String,
    offer: Option<Release>,
}
pub(crate) struct Restart;
impl EventEmitter<Restart> for Updates {}

impl Updates {
    pub fn new(paths: ApplicationPaths, prefs: &Preferences, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            let mut delay = 5;
            loop {
                cx.background_executor().timer(Duration::from_secs(delay)).await;
                if this.update(cx, |this, cx| this.check(false, cx)).is_err() {
                    break;
                }
                delay = 3600;
            }
        })
        .detach();
        Self {
            paths,
            policy: PolicySource::select(prefs, policy::organization()),
            badge: None,
            ready: false,
            restart: false,
            waiting: false,
            busy: false,
            message: String::new(),
            offer: None,
        }
    }
    pub fn configure(&mut self, prefs: &Preferences, cx: &mut Context<Self>) {
        self.policy = PolicySource::select(prefs, policy::organization());
        cx.notify();
    }
    fn check(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.busy || self.ready || (!manual && !automatic_check(self.policy.automatic, cfg!(debug_assertions))) {
            return;
        }
        self.offer = None;
        self.badge = None;
        if self.policy.disabled {
            self.message = self.policy.reason.clone().unwrap_or_default();
            cx.notify();
            return;
        }
        self.busy = true;
        self.message = "Checking for updates…".into();
        let policy = self.policy.clone();
        let root = self.paths.root.clone();
        client::unary(
            cx,
            async move {
                let address = policy.address().await?;
                tokio::task::spawn_blocking(move || {
                    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
                    let result = source(address)?.check(&version(), &Install::detect()).map_err(|e| e.to_string());
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
                    let prefs = file::save(&root, |s| s.updates.checked = Some(now)).map_err(|e| e.to_string())?;
                    Ok::<_, String>(result?.filter(|r| manual || prefs.updates.skip != Some(r.version.to_string())))
                })
                .await
                .map_err(|e| e.to_string())?
            },
            move |this, result, cx| {
                this.busy = false;
                match result {
                    Ok(Some(offer)) => {
                        this.message = format!("Dokime {} is available.", offer.version);
                        let automatic = !manual && this.policy.automatic && offer.asset.is_some();
                        this.offer = Some(offer);
                        this.badge = Some("Update Available");
                        if automatic {
                            this.download(cx);
                        }
                    }
                    Ok(None) => this.message = format!("Dokime {} is up to date.", version()),
                    Err(error) => this.message = error,
                }
                cx.notify();
            },
        )
        .detach();
        cx.notify();
    }
    fn download(&mut self, cx: &mut Context<Self>) {
        let Some(release) = self.offer.clone() else { return };
        if self.busy || self.policy.disabled || self.ready {
            return;
        }
        self.busy = true;
        self.badge = Some("Downloading Update…");
        self.message = "Downloading Update…".into();
        let folder = self.paths.cache().join("updates");
        cx.spawn(async move |this, cx| {
            let download = cx
                .background_spawn(async move {
                    let path =
                        source(String::new())?.download(&release, &folder.join("downloads"), |_, _| {}).map_err(|e| e.to_string())?;
                    Ok::<_, String>((path, release.version, folder))
                })
                .await;
            let result = match download {
                Ok((path, version, folder)) => {
                    if this
                        .update(cx, |this, cx| {
                            this.badge = Some("Installing Update…");
                            this.message = "Installing Update…".into();
                            cx.notify();
                        })
                        .is_err()
                    {
                        return;
                    }
                    cx.background_spawn(async move { Install::detect().stage(&path, &version, &folder).map_err(|e| e.to_string()) }).await
                }
                Err(e) => Err(e),
            };
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(_) => {
                        this.ready = true;
                        this.badge = Some("Restart to Update");
                        this.message = "The update is ready.".into();
                    }
                    Err(error) => {
                        this.badge = Some("Update Available");
                        this.message = error;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    #[cfg(test)]
    pub(crate) fn preview(&mut self, label: &'static str, cx: &mut Context<Self>) {
        self.badge = Some(label);
        self.message = label.into();
        self.busy = label.ends_with('…');
        self.ready = label == "Restart to Update";
        self.offer = Some(Release {
            version: Version::new(1, 0, 0),
            notes: "Release notes".into(),
            page: Some("https://example.org/".into()),
            asset: Some(super::Asset {
                url: String::new(),
                signature: String::new(),
                size: None,
            }),
        });
        cx.notify();
    }
    pub fn show(&mut self, check: bool, window: &mut Window, cx: &mut Context<Self>) {
        if check {
            self.check(true, cx)
        }
        let owner = cx.entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let state = owner.read(cx);
            let message = div().child(state.message.clone());
            #[cfg(test)]
            let message = {
                use gpui_kit::test::TestSupportExt;
                message.id(SharedString::from(state.message.clone())).test_support()
            };
            let mut body = v_flex().gap_3().child(message);
            let mut actions = h_flex().gap_2().flex_wrap();
            if state.waiting {
                let reason = div().child("Waiting for the local execution to finish before restarting.");
                #[cfg(test)]
                let reason = {
                    use gpui_kit::test::TestSupportExt;
                    reason.id("execution-wait").test_support()
                };
                body = body.child(reason)
            }
            if let Some(release) = &state.offer {
                if !release.notes.is_empty() {
                    body = body.child(div().id("release-notes").max_h(px(240.)).overflow_y_scrollbar().child(release.notes.clone()));
                }
                if state.ready {
                    let owner = owner.clone();
                    actions = actions.child(
                        Button::new("restart")
                            .primary()
                            .label("Restart Now")
                            .on_click(move |_, _, cx| owner.update(cx, |_, cx| cx.emit(Restart))),
                    );
                } else if !state.busy {
                    if release.asset.is_some() {
                        let owner = owner.clone();
                        actions = actions.child(
                            Button::new("download")
                                .primary()
                                .label("Download and Install")
                                .on_click(move |_, _, cx| owner.update(cx, |this, cx| this.download(cx))),
                        );
                    }
                    if let Some(url) = release.page.clone().filter(|url| url.starts_with("https://") || url.starts_with("http://")) {
                        actions = actions
                            .child(Button::new("open-release").label("Open Download Page").on_click(move |_, _, cx| cx.open_url(&url)));
                    }
                    let owner = owner.clone();
                    let version = release.version.to_string();
                    actions = actions.child(Button::new("skip").ghost().label("Skip This Version").on_click(move |_, window, cx| {
                        owner.update(cx, |this, cx| match file::save(&this.paths.root, |s| s.updates.skip = Some(version.clone())) {
                            Ok(_) => {
                                this.badge = None;
                                this.offer = None;
                                cx.notify();
                                window.close_dialog(cx);
                            }
                            Err(e) => {
                                this.message = e.to_string();
                                cx.notify();
                            }
                        });
                    }));
                }
            }
            dialog.title("Software Update").w(px(640.)).child(body.child(actions))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{ApplicationPaths, Install, Updates, Version, automatic_check, source};
    use crate::testing::{act, open};
    use gpui_kit::{AppContext, TestAppContext, test::TestWindowExt};

    #[gpui_kit::test]
    fn manual_check_shows_progress_and_a_page_only_release(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let feed = dir.path().join("latest.json");
        std::fs::write(&feed, r#"{"version":"2.0.0","page":"https://example.org/release","notes":"Release notes"}"#).unwrap();
        let (handle, _) = open(cx, |_, _| gpui_kit::Empty);
        let updates = cx.update(|cx| cx.new(|cx| Updates::new(ApplicationPaths::new(dir.path()), &Default::default(), cx)));
        act(handle, cx, |w, cx| {
            updates.update(cx, |u, cx| {
                u.policy.feed = url::Url::from_file_path(feed).unwrap().into();
                u.show(true, w, cx);
            });
            w.render_frame(cx);
            assert!(w.find("Checking for updates…").visible());
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while updates.read_with(cx, |u, _| u.busy) {
            assert!(std::time::Instant::now() < deadline);
            cx.run_until_parked();
            std::thread::yield_now();
        }
        act(handle, cx, |w, cx| {
            assert!(w.find("Dokime 2.0.0 is available.").visible());
            assert!(w.try_find("download").is_none());
            w.click("open-release", cx);

            w.click("skip", cx);
        });
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.org/release"));
        let prefs = super::file::load(dir.path()).unwrap().updates;
        assert!(prefs.checked.is_some());
        assert_eq!(prefs.skip.as_deref(), Some("2.0.0"));
    }

    #[test]
    fn development_and_opt_out_suppress_automatic_checks() {
        assert!(!automatic_check(true, true));
        assert!(!automatic_check(false, false));
        assert!(automatic_check(true, false));
    }
    #[test]
    fn file_feed_refuses_invalid_signature() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("dokime-2.0.0-test.zip");
        let feed = tmp.path().join("latest.json");
        std::fs::write(&file, b"invalid").unwrap();
        let install = Install::Setup { exe: tmp.path().join("dokime.exe") };
        let json = serde_json::json!({"version":"2.0.0","platforms":{(install.platform_keys()[0].clone()):{"url":url::Url::from_file_path(file).unwrap().as_str(),"signature":"invalid"}}});
        std::fs::write(&feed, json.to_string()).unwrap();
        let source = source(url::Url::from_file_path(feed).unwrap().into()).unwrap();
        let release = source.check(&Version::new(1, 0, 0), &install).unwrap().unwrap();
        assert!(matches!(source.download(&release, &tmp.path().join("download"), |_, _| {}), Err(super::super::Error::Signature(_))));
    }
}
