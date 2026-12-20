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
    SecretImportAction, SecretImportChoice, SecretsExportOptions, SecretsImportOptions, SecretsListOptions, SecretsSetOptions,
};
use dokime_sdk::{Metadata, SecretWritable};
use gpui_kit::component::h_flex;
use gpui_kit::component::{Disableable as _, button::ButtonVariants as _};
use tonic::Status;

pub(super) struct Secrets {
    pub(super) generation: u64,
    entries: Vec<Metadata>,
}

pub(super) async fn read(host: Host) -> Result<Secrets, Status> {
    let context = host.call_options().map_err(|_| Status::unavailable("Disconnected"))?;
    let list = host.client().secrets.list_with(SecretsListOptions { context, ..Default::default() }).await?;
    Ok(Secrets {
        generation: list.generation,
        entries: list.entries.into_iter().filter_map(|s| s.metadata).collect(),
    })
}

impl Settings {
    pub(super) fn secrets(&self, cx: &Context<Self>) -> Vec<SettingItem> {
        let data = self.secrets.read(cx);
        let Some(Secrets { generation, entries }) = &data.value else { return unavailable(data) };
        let generation = *generation;
        let add = Self::action(cx, move |this, w, cx| this.edit_secret(None, generation, w, cx));
        let names = entries.iter().map(|m| m.identifier.clone()).collect::<Vec<_>>();
        let export = Self::choose(cx, Some("secrets.dokime"), move |host, path| {
            let names = names.clone();
            async move {
                if names.is_empty() {
                    return Err(Status::failed_precondition("No secrets"));
                }
                let context = context(&host)?;
                let archive = host
                    .client()
                    .secrets
                    .export_with(names, generation, SecretsExportOptions { context, ..Default::default() })
                    .await?
                    .archive
                    .ok_or_else(|| Status::data_loss("Missing archive"))?;
                write_private(path, &archive.data)
            }
        });
        let import = Self::choose(cx, None, move |host, path| async move {
            let bytes = std::fs::read(path).map_err(|_| Status::invalid_argument("Cannot read archive"))?;
            let api = &host.client().secrets;
            let options = || {
                Ok::<_, Status>(SecretsImportOptions {
                    context: context(&host)?,
                    request_id: None,
                })
            };
            let preview = api
                .import_with(bytes.clone(), vec![], 0, true, options()?)
                .await?
                .preview
                .ok_or_else(|| Status::data_loss("Missing preview"))?;
            let choices = preview
                .entries
                .into_iter()
                .filter(|e| e.exists)
                .filter_map(|e| e.metadata)
                .map(|m| SecretImportChoice {
                    identifier: m.identifier,
                    action: SecretImportAction::Skip as i32,
                })
                .collect();
            api.import_with(bytes, choices, preview.generation, false, options()?).await?;
            Ok(())
        });
        // Export warns before writing, since the archive carries the secrets it holds.
        let export: RowAction = Rc::new(move |window, cx| {
            let export = export.clone();
            crate::components::Confirm {
                title: "Export Secrets?".into(),
                description: "Anyone with the archive can import these secrets. Store it securely and delete it once imported.".into(),
                action: "Export".into(),
                destructive: false,
            }
            .open(window, cx, move |w, cx| export(w, cx));
        });
        let empty = entries.is_empty();
        let mut items =
            vec![row("Stored Secrets", "Credentials plugins read, kept on the server. Import keeps existing ones.", None, move |cx| {
                h_flex()
                    .gap_1()
                    .child(button(cx, "Import", import.clone()))
                    .child(button(cx, "Export", export.clone()).disabled(empty))
                    .child(button(cx, "Add Secret", add.clone()).primary())
            })];
        if empty {
            items.push(SettingItem::render(|_, _, cx| {
                crate::components::notice_card(crate::components::Notice::Empty("No Stored Secrets".into()), cx)
            }));
        }
        for metadata in entries {
            let m = metadata.clone();
            let edit = Self::action(cx, move |this, w, cx| this.edit_secret(Some(m.clone()), generation, w, cx));
            items.push(row(metadata.label.clone(), "Stored securely on the backend.", None, move |cx| button(cx, "Edit", edit.clone())));
        }
        items
    }

    pub(super) fn edit_secret(&mut self, metadata: Option<Metadata>, generation: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = self.session.read(cx).client.clone() else { return };
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        let value = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("New Secret Value"));
        if let Some(m) = &metadata {
            name.update(cx, |s, cx| s.set_value(m.label.clone(), window, cx));
        }
        let owner = cx.weak_entity();
        let generation_id = self.session.read(cx).status.connection.generation.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let body = v_flex().gap_3().child(Input::new(&name).id("secret-name")).child(Input::new(&value).id("secret-value"));
            let (owner, name, value, metadata, host, id) =
                (owner.clone(), name.clone(), value.clone(), metadata.clone(), host.clone(), generation_id.clone());
            dialog.title(if metadata.is_some() { "Edit Secret" } else { "Add Secret" }).child(body).child(button(
                cx,
                "Store Secret",
                Rc::new(move |w, cx| {
                    let label = name.read(cx).value().trim().to_owned();
                    if label.is_empty() || value.read(cx).value().is_empty() {
                        return;
                    }
                    let mut m = metadata.clone().unwrap_or_else(|| Metadata {
                        identifier: label.to_lowercase().split_whitespace().collect::<Vec<_>>().join("."),
                        ..Default::default()
                    });
                    m.label = label;
                    let secret = value.read(cx).value().to_string();
                    value.update(cx, |v, cx| v.set_value("", w, cx));
                    w.close_dialog(cx);
                    let host = host.clone();
                    let _ = owner.update(cx, |this, cx| {
                        if this.session.read(cx).status.connection.generation != id {
                            return;
                        }
                        this.run(
                            async move {
                                let options = SecretsSetOptions {
                                    request_id: None,
                                    context: context(&host)?,
                                };
                                host.client()
                                    .secrets
                                    .set_with(
                                        m.identifier.clone(),
                                        SecretWritable { metadata: Some(m), value: Some(secret) },
                                        generation.to_be_bytes().to_vec(),
                                        options,
                                    )
                                    .await?;
                                Ok(())
                            },
                            cx,
                        );
                    });
                }),
            ))
        });
    }
}
