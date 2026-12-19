// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;
use crate::connection::host::Session as Host;
use dokime_client_internal::{
    AccessCertificatesCreateOptions, AccessListenerGetOptions, AccessListenerSetOptions, AccessPairingsDeleteOptions,
    AccessPairingsListOptions,
};
use harmos_protocol::host::access::{ListenerGetResponse, Pairing};
use tonic::Status;

pub(super) struct Remote {
    listener: ListenerGetResponse,
    pairings: Vec<Pairing>,
}

pub(super) async fn read(host: Host) -> Result<Remote, Status> {
    let api = &host.client().access;
    let (listener, pairings) = tokio::try_join!(
        api.listener.get_with(AccessListenerGetOptions { context: context(&host)? }),
        api.pairings.list_with(AccessPairingsListOptions { at: None, context: context(&host)? })
    )?;
    Ok(Remote { listener, pairings: pairings.pairings })
}

impl Settings {
    pub(super) fn remote(&self, cx: &Context<Self>) -> Vec<SettingItem> {
        let data = self.remote.read(cx);
        let Some(remote) = &data.value else { return unavailable(data) };
        let session = self.session.read(cx);
        let Some(host) = session.client.clone() else { return unavailable(data) };
        let Some(value) = remote.listener.value.clone() else { return unavailable(data) };
        let enabled = value.enabled;
        let endpoint = value.endpoint.clone();
        let revision = remote.listener.revision.clone();
        let local = matches!(session.status.ownership, crate::native_session::BackendOwnership::OwnedLocal);
        let toggle = Self::action(cx, {
            let host = host.clone();
            let revision = revision.clone();
            let mut next = value.clone();
            next.enabled = !enabled;
            move |this, _, cx| {
                let (host, next, revision) = (host.clone(), next.clone(), revision.clone());
                this.run(
                    async move {
                        host.client()
                            .access
                            .listener
                            .set_with(next, revision, AccessListenerSetOptions { context: context(&host)? })
                            .await?;
                        if local && enabled && cfg!(windows) {
                            let status = super::firewall::run("Remove", 0, String::new())
                                .await
                                .map_err(|_| Status::permission_denied("Firewall"))?;
                            if status.message.is_some() {
                                return Err(Status::permission_denied("Firewall"));
                            }
                        }
                        Ok(())
                    },
                    cx,
                );
            }
        });
        let edit = Self::action(cx, {
            let host = host.clone();
            let endpoint = endpoint.clone();
            move |_, window, cx| {
                let (host, mut next, revision) = (host.clone(), value.clone(), revision.clone());
                Self::text("Listener Address", &endpoint, window, cx, move |this, address, cx| {
                    next.endpoint = address;
                    let (host, next, revision) = (host.clone(), next.clone(), revision.clone());
                    this.run(
                        async move {
                            host.client()
                                .access
                                .listener
                                .set_with(next, revision, AccessListenerSetOptions { context: context(&host)? })
                                .await?;
                            Ok(())
                        },
                        cx,
                    );
                });
            }
        });
        let mut rows = vec![
            row("Remote Listener", "Allow connections from paired devices.", enabled.then(|| toggle.clone()), move |cx| {
                let toggle = toggle.clone();
                Switch::new("remote-enabled").min_h(super::control_height(cx)).checked(enabled).on_click(move |_, w, cx| toggle(w, cx))
            }),
            row("Listener Address", endpoint, None, move |cx| button(cx, "Edit", edit.clone())),
        ];
        let rotate = Self::action(cx, {
            let host = host.clone();
            move |_, window, cx| {
                let owner = cx.weak_entity();
                let host = host.clone();
                crate::components::Confirm {
                    title: "Rotate Certificate?".into(),
                    description: "Existing access files will stop working.".into(),
                    action: "Rotate Certificate".into(),
                    destructive: true,
                }
                .open(window, cx, move |_, cx| {
                    let host = host.clone();
                    let _ = owner.update(cx, |this, cx| {
                        this.run(
                            async move {
                                host.client()
                                    .access
                                    .certificates
                                    .create_with(AccessCertificatesCreateOptions { context: context(&host)? })
                                    .await?;
                                Ok(())
                            },
                            cx,
                        )
                    });
                });
            }
        });
        rows.push(row("Certificate", "Replace the certificate pinned by paired clients.", None, move |cx| {
            button(cx, "Rotate Certificate", rotate.clone())
        }));
        if enabled {
            let create = Self::choose(cx, Some("access.pair"), |host, path| async move {
                let label = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Desktop").to_owned();
                let (pairing, id) = dokime_client_internal::create_pairing(host.client(), &context(&host)?, label).await?;
                let saved = pairing
                    .to_bytes()
                    .map_err(|_| Status::invalid_argument("Invalid pairing"))
                    .and_then(|bytes| write_private(path.with_extension("pair"), &bytes));
                if saved.is_err() {
                    host.client().access.pairings.delete_with(id, AccessPairingsDeleteOptions { context: context(&host)? }).await?;
                }
                saved
            });
            rows.push(row("Access Files", "Share each file securely with one device.", None, move |cx| {
                button(cx, "Create Access File", create.clone())
            }));
        }
        for pairing in &remote.pairings {
            let host = host.clone();
            let id = pairing.id.clone();
            let delete = Self::action(cx, move |this, _, cx| {
                let (host, id) = (host.clone(), id.clone());
                this.run(
                    async move {
                        host.client().access.pairings.delete_with(id, AccessPairingsDeleteOptions { context: context(&host)? }).await?;
                        Ok(())
                    },
                    cx,
                );
            });
            rows.push(row(pairing.label.clone(), "Paired device", None, move |cx| button(cx, "Revoke", delete.clone())));
        }
        if cfg!(windows)
            && enabled
            && local
            && let Ok(address) = remote.listener.bound_endpoint.parse::<std::net::SocketAddr>()
            && !address.ip().to_canonical().is_loopback()
        {
            let firewall = |action| {
                Self::action(cx, move |this, _, cx| {
                    this.notice = None;
                    client::unary(cx, super::firewall::run(action, address.port(), address.ip().to_string()), |this, result, cx| {
                        this.notice = Some(match result {
                            Ok(status) => status.message.unwrap_or_else(|| {
                                if status.required {
                                    "Windows Firewall requires access for the listener."
                                } else {
                                    "Windows Firewall allows the listener."
                                }
                                .into()
                            }),
                            Err(_) => "Could not verify Windows Firewall access.".into(),
                        });
                        cx.notify();
                    })
                    .detach();
                })
            };
            let check = firewall("Check");
            let allow = firewall("Allow");
            rows.push(row("Windows Firewall", "Allow access only on trusted networks.", None, move |cx| {
                component::h_flex().gap_1().child(button(cx, "Check Access", check.clone())).child(button(
                    cx,
                    "Allow Access",
                    allow.clone(),
                ))
            }));
        }
        rows
    }
    pub(super) fn text(
        title: &'static str, value: &str, window: &mut Window, cx: &mut Context<Self>,
        edit: impl FnMut(&mut Self, String, &mut Context<Self>) + 'static,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |s, cx| s.set_value(value.to_owned(), window, cx));
        let mut edit = edit;
        let editor = input.clone();
        let dialog_id = window.open_dialog(cx, move |dialog, _, cx| {
            dialog.title(title).child(Input::new(&editor).min_h(control_height(cx))).child(Self::apply_button(editor.clone(), cx))
        });
        cx.subscribe_in(&input, window, move |this, input, event: &InputEvent, w, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                let text = input.read(cx).value().trim().to_owned();
                w.close_dialog_by_id(dialog_id, cx);
                edit(this, text, cx);
            }
        })
        .detach();
    }
}
