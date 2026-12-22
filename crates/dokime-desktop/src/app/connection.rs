// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::{
    client,
    components::{Confirm, ErrorCard, path_pill},
    connection::{ConnectionError, registry},
    native_session::{self, BackendSelection, DesktopSessionError as Failure, StorageBackupDestination, StorageResetReason},
    paths::ApplicationPaths,
    state::Session,
};
use component::scroll::ScrollableElement as _;
use component::{ActiveTheme, Disableable, Sizable, button::Button, button::ButtonVariants as _, v_flex};
use gpui_kit::*;

pub struct Connection {
    session: Entity<Session>,
    paths: ApplicationPaths,
    profiles: Vec<registry::Profile>,
    error: Option<Failure>,
    local: bool,
    resetting: bool,
    task: Option<Task<()>>,
}

impl Connection {
    pub fn new(session: Entity<Session>, paths: ApplicationPaths, cx: &mut Context<Self>) -> Self {
        cx.observe(&session, |_, _, cx| cx.notify()).detach();
        let mut this = Self {
            session,
            paths,
            profiles: vec![],
            error: None,
            local: false,
            resetting: false,
            task: None,
        };
        if this.session.read(cx).client.is_none() {
            client::unary(cx, registry::load(), |this, result, cx| {
                match result {
                    Ok(doc) => this.profiles = doc.profiles,
                    Err(error) => tracing::warn!(?error, "Read saved backends"),
                }
                cx.notify();
            })
            .detach();
            this.launch(cx);
        }
        this
    }

    fn launch(&mut self, cx: &mut Context<Self>) {
        match native_session::launch::parse(std::env::args().skip(1)) {
            Ok(Some(request)) => self.select(BackendSelection::Attach { request }, cx),
            Ok(None) => self.select(BackendSelection::OwnedLocal, cx),
            Err(message) => self.error = Some(Failure::Startup { message, diagnostics: None }),
        }
    }

    fn select(&mut self, selection: BackendSelection, cx: &mut Context<Self>) {
        self.local = matches!(selection, BackendSelection::OwnedLocal);
        let desktop = self.session.read(cx).desktop.clone();
        self.start(async move { desktop.select(selection).await }, cx);
    }

    fn start(
        &mut self, work: impl Future<Output = Result<native_session::DesktopSessionSnapshot, Failure>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.error = None;
        self.task = Some(client::unary(cx, work, |this, result, cx| {
            this.task = None;
            this.resetting = false;
            this.error = result.err();
            cx.notify();
        }));
        cx.notify();
    }

    fn confirm_reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.paths.clone();
        let handle = window.window_handle();
        self.task = Some(client::unary(cx, async move { native_session::storage_backup_destination(&paths) }, move |this, result, cx| {
            this.task = None;
            cx.notify();
            let destination = match result {
                Ok(value) => value,
                Err(error) => {
                    this.error = Some(error);
                    return;
                }
            };
            let owner = cx.weak_entity();
            let _ = handle.update(cx, move |_, window, cx| {
                Confirm {
                    title: "Back Up and Reset Local Storage?".into(),
                    description: format!(
                        "Save {} to {} and start with empty evidence storage. Plugins, settings, identity and secrets are kept.",
                        destination.directory, destination.archive
                    )
                    .into(),
                    action: "Back Up and Reset".into(),
                    destructive: true,
                }
                .open(window, cx, move |_, cx| {
                    let _ = owner.update(cx, |this, cx| this.reset(destination.clone(), cx));
                });
            });
        }));
        cx.notify();
    }

    fn reset(&mut self, destination: StorageBackupDestination, cx: &mut Context<Self>) {
        self.resetting = true;
        let paths = self.paths.clone();
        let desktop = self.session.read(cx).desktop.clone();
        self.start(async move { native_session::backup_reset_local_storage(&paths, &desktop, destination).await }, cx);
    }
}

fn describe(error: &Failure) -> String {
    match error {
        Failure::Startup { message, .. }
        | Failure::Shutdown { message }
        | Failure::StorageReset { message, .. }
        | Failure::BackendRunning { message, .. } => message.clone(),
        Failure::Archived { error, .. } => describe(error),
        Failure::Connection { error } => match error {
            ConnectionError::Registry { message, .. }
            | ConnectionError::InvalidTarget { message }
            | ConnectionError::ExecutionRejected { message, .. } => message.clone(),
            ConnectionError::Transport { cause } | ConnectionError::BackendUnavailable { cause } => cause.clone(),
            ConnectionError::AuthenticationRequired | ConnectionError::Unauthenticated | ConnectionError::PermissionDenied => {
                "Access denied. Check the saved pairing.".into()
            }
            ConnectionError::IdentityChanged => "The backend identity changed. Verify the pairing.".into(),
            ConnectionError::IncompatibleApi => "This backend requires a different desktop version.".into(),
            _ => "Check the backend and try again.".into(),
        },
        _ => "The local backend is unavailable.".into(),
    }
}

impl Render for Connection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = &self.session.read(cx).status;
        let mut body = v_flex().w(px(520.)).gap_4().child(div().font_family(crate::fonts::heading(cx)).text_3xl().child("Dokime"));
        if self.task.is_some() {
            let phase = match status.phase.as_deref() {
                Some("storage") => "Opening Storage",
                Some("plugins") => "Loading Plugins",
                Some("requests") => "Accepting Requests",
                Some("sidecars") => "Starting Sidecars",
                Some("stopping") => "Stopping Backend",
                Some("archiving") => "Backing Up Local Storage",
                Some("deleting") => "Deleting Local Storage",
                Some("starting") => "Starting Backend",
                _ if self.resetting => "Resetting Local Storage",
                _ if self.local => "Starting Backend",
                _ => "Connecting to Backend",
            };
            body = body
                .child(div().text_color(cx.theme().muted_foreground).child(phase))
                .children(status.archived_bytes.map(|n| format!("{} Backed Up", dokime_presentation::artifacts::size(n))))
                .child(
                    Button::new("cancel")
                        .min_h(crate::settings_page::control_height(cx))
                        .label("Cancel")
                        .disabled(self.resetting)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let desktop = this.session.read(cx).desktop.clone();
                            this.start(async move { desktop.disconnect().await }, cx);
                        })),
                );
        } else {
            body = body
                .child(
                    Button::new("local")
                        .min_h(crate::settings_page::control_height(cx))
                        .primary()
                        .label("Start Local Backend")
                        .on_click(cx.listener(|this, _, _, cx| this.select(BackendSelection::OwnedLocal, cx))),
                )
                .children(self.profiles.iter().map(|profile| {
                    let identifier = profile.identifier.clone();
                    Button::new(SharedString::from(identifier.clone()))
                        .min_h(crate::settings_page::control_height(cx))
                        .label(profile.label.clone())
                        .on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.select(BackendSelection::Profile { identifier: identifier.clone() }, cx)
                            }),
                        )
                }));
            if let Some(error) = &self.error {
                let cause = if let Failure::Archived { archive, error } = error {
                    body = body.child(path_pill(archive.clone(), cx));
                    error.as_ref()
                } else {
                    error
                };
                let details = if let Failure::Startup { diagnostics: Some(d), .. } = cause { d.log.clone().map(Into::into) } else { None };
                let mut recovery = vec![];
                if !self.local
                    && matches!(cause, Failure::Connection { .. })
                    && matches!(native_session::launch::parse(std::env::args().skip(1)), Ok(Some(_)))
                {
                    recovery.push(
                        Button::new("retry")
                            .min_h(crate::settings_page::control_height(cx))
                            .small()
                            .label("Retry Connection")
                            .on_click(cx.listener(|this, _, _, cx| this.launch(cx)))
                            .into_any_element(),
                    );
                }
                if self.local
                    && !matches!(
                        cause,
                        Failure::BackendRunning { .. }
                            | Failure::StorageReset {
                                reason: StorageResetReason::BackendRunning,
                                ..
                            }
                    )
                {
                    recovery.push(
                        Button::new("reset")
                            .min_h(crate::settings_page::control_height(cx))
                            .danger()
                            .small()
                            .label("Back Up and Reset…")
                            .on_click(cx.listener(|this, _, window, cx| this.confirm_reset(window, cx)))
                            .into_any_element(),
                    );
                }
                body = body.child(
                    ErrorCard {
                        title: "Backend Connection Failed".into(),
                        message: describe(cause).into(),
                        details,
                        recovery,
                    }
                    .render(cx),
                );
            }
        }
        if self.task.is_none() {
            body = body.child(Button::new("settings").min_h(crate::settings_page::control_height(cx)).ghost().label("Settings").on_click(
                cx.listener(|this, _, _, cx| {
                    this.session
                        .update(cx, |session, cx| session.navigate(crate::route::Route::Settings(crate::route::Section::Connection), cx));
                }),
            ));
        }
        v_flex().id("connect").size_full().overflow_y_scrollbar().items_center().justify_center().child(body)
    }
}
