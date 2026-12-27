// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;
use crate::{
    components::Confirm,
    connection::host::Session as Host,
    native_session::{self, BackendSelection},
};
use dokime_client_internal::{
    ApplicationSettings, SettingsGetOptions, SettingsSetOptions, SourcesGetResponse, StatusDiagnosticsGetOptions, StorageSourcesGetOptions,
    StorageSourcesSetOptions, host::SettingsGetResponse,
};
use gpui_kit::component::h_flex;

pub(super) async fn read(host: Host) -> Result<SettingsGetResponse, tonic::Status> {
    let context = host.call_options().map_err(|e| tonic::Status::internal(e.to_string()))?;
    host.client().settings.get_with(SettingsGetOptions { context, ..Default::default() }).await
}

impl Settings {
    fn mutate(&mut self, edit: impl FnOnce(&mut ApplicationSettings), cx: &mut Context<Self>) {
        let Some(host) = self.session.read(cx).client.clone() else { return };
        let Some(snapshot) = self.host.read(cx).value.clone() else { return };
        let Some(mut value) = snapshot.value else { return };
        edit(&mut value);
        self.notice = None;
        client::unary(
            cx,
            async move {
                let options = SettingsSetOptions {
                    context: host.call_options().map_err(|e| e.to_string())?,
                    request_id: None,
                };
                host.client().settings.set_with(value, snapshot.revision, options).await.map_err(|e| crate::client::reason(&e).to_owned())
            },
            |this, result, cx| {
                this.notice = result.err();
                this.session.update(cx, |session, cx| session.invalidate(Change::Settings, cx));
                cx.notify();
            },
        )
        .detach();
    }

    /// Who runs the tests from this app. Saved with the app's own settings and sent with every
    /// cycle and execution it creates; empty lets the host name the signed-in OS user.
    pub(super) fn identity(&self) -> Vec<SettingItem> {
        let file = crate::settings::path(&self.paths.root);
        let current = crate::settings::load(&file).ok().and_then(|s| s.operator).unwrap_or_default();
        let control = self.inline("Operator", current, "", move |this, text, cx| {
            let operator = (!text.is_empty()).then(|| text.chars().take(80).collect::<String>());
            let store = crate::settings::Store::new(file.clone());
            let saved = store.update(|settings| {
                settings.operator = operator;
                Ok(())
            });
            this.notice = saved.err().map(|e| format!("Could not save the operator: {e}"));
            cx.notify();
        });
        let operator = row("Operator", "Who runs the tests from this computer. Leave empty to use the signed-in user.", None, control);
        vec![also_found_by(operator, &["name", "tester"])]
    }

    pub(super) fn preferences(&self, section: Section, cx: &Context<Self>) -> Vec<SettingItem> {
        let snapshot = self.host.read(cx);
        let Some(value) = snapshot.value.as_ref().and_then(|v| v.value.as_ref()) else {
            return unavailable(snapshot);
        };
        match section {
            Section::Reports => {
                let report = value.report.unwrap_or_default();
                let owner = cx.weak_entity();
                vec![
                    self.number(
                        ("Report Points", "Maximum plot points per trace."),
                        report.plot_points.into(),
                        15360,
                        ("", 1),
                        |this, n, cx| {
                            if let Ok(n) = u32::try_from(n) {
                                this.mutate(|v| v.report.get_or_insert_default().plot_points = n, cx)
                            }
                        },
                        cx,
                    ),
                    choice(
                        "Report Downsampling",
                        "How to reduce large traces.",
                        report.plot_downsample.saturating_sub(1).clamp(0, 3) as usize,
                        3,
                        &["Raw", "Min Max", "LTTB", "Auto"],
                        move |i| {
                            let owner = owner.clone();
                            Rc::new(move |_, cx| {
                                let _ = owner.update(cx, |this, cx| {
                                    this.mutate(|v| v.report.get_or_insert_default().plot_downsample = i as i32 + 1, cx)
                                });
                            })
                        },
                    ),
                ]
            }
            _ => {
                use gpui_kit::component::{Sizable, button::Button, menu::DropdownMenu};
                let current = value.sync.as_ref().map_or("", |v| v.plugin.as_str());
                let mut stores = vec![(String::new(), "Off".to_owned())];
                if let Some(status) = self.session.read(cx).runtime.as_ref().and_then(|v| v.sync.as_ref()) {
                    stores.extend(
                        status
                            .stores
                            .iter()
                            .map(|s| (s.plugin.clone(), if s.label.is_empty() { "Shared Store".into() } else { s.label.clone() })),
                    );
                }
                // No plugin provides a shared store: say so and point at Plugins, rather than a
                // picker whose only choice is Off.
                if stores.len() == 1 {
                    let open = Self::action(cx, |this, w, cx| this.present(Some(Route::Settings(Section::Plugins)), w, cx));
                    return vec![row(
                        "Shared Store",
                        "No installed plugin provides a shared store. Install one to share sealed executions with other machines.",
                        None,
                        move |cx| button(cx, "Open Plugins", open.clone()),
                    )];
                }
                let current_on = !current.is_empty();
                let label = stores.iter().find(|s| s.0 == current).map_or_else(|| "Unavailable Store".to_string(), |s| s.1.clone());
                let owner = cx.weak_entity();
                let reset = (!current.is_empty())
                    .then(|| Self::action(cx, |this, _, cx| this.mutate(|v| v.sync.get_or_insert_default().plugin.clear(), cx)));
                let only = (stores.len() == 2).then(|| stores[1].0.clone());
                let store = row("Shared Store", "Share sealed executions with other machines.", reset, move |cx| {
                    // One store is simply on or off.
                    if let Some(plugin) = only.clone() {
                        let (owner, on) = (owner.clone(), current_on);
                        return gpui_kit::component::switch::Switch::new("sync-store")
                            .checked(on)
                            .on_click(move |_, _, cx| {
                                let plugin = if on { String::new() } else { plugin.clone() };
                                let _ = owner.update(cx, |this, cx| this.mutate(|v| v.sync.get_or_insert_default().plugin = plugin, cx));
                            })
                            .into_any_element();
                    }
                    let stores = stores.clone();
                    let owner = owner.clone();
                    Button::new("sync-store")
                        .small()
                        .min_h(super::control_height(cx))
                        .outline()
                        .label(label.clone())
                        .dropdown_caret(true)
                        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                            stores.iter().fold(menu, |menu, (plugin, label)| {
                                let (plugin, owner) = (plugin.clone(), owner.clone());
                                menu.item(crate::components::menu_item(label.clone()).on_click(move |_, _, cx| {
                                    let _ = owner
                                        .update(cx, |this, cx| this.mutate(|v| v.sync.get_or_insert_default().plugin = plugin.clone(), cx));
                                }))
                            })
                        })
                        .into_any_element()
                });
                if !current_on {
                    return vec![store];
                }
                vec![
                    store,
                    self.number(
                        ("Sync Interval", "Delay between automatic syncs."),
                        value.sync.as_ref().map_or(60000, |s| s.interval_ms),
                        60000,
                        ("s", 1000),
                        |this, n, cx| this.mutate(|v| v.sync.get_or_insert_default().interval_ms = n, cx),
                        cx,
                    ),
                ]
            }
        }
    }
    fn connect(&mut self, selection: BackendSelection, cx: &mut Context<Self>) {
        let desktop = self.session.read(cx).desktop.clone();
        self.notice = Some("Connecting…".into());
        cx.notify();
        client::unary(cx, async move { desktop.select(selection).await }, |this, result, cx| {
            this.notice = Some(if result.is_ok() { "Connected." } else { "Could not connect to the selected backend." }.into());
            cx.notify();
        })
        .detach();
    }
    pub(super) fn backends(&self, cx: &Context<Self>) -> Vec<SettingItem> {
        let import = Self::action(cx, |_, _, cx| {
            let chosen = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Import Pairing".into()),
            });
            cx.spawn(async move |this, cx| {
                let Ok(Ok(Some(paths))) = chosen.await else { return };
                let Some(path) = paths.into_iter().next() else { return };
                let _ = this.update(cx, |this, cx| {
                    let desktop = this.session.read(cx).desktop.clone();
                    client::unary(
                        cx,
                        async move { registry::import_path(&desktop, &registry::Registry::default(), path, None).await },
                        |this, result, cx| this.profiles(result, cx),
                    )
                    .detach();
                });
            })
            .detach();
        });
        let mut items = vec![row("Saved Backends", "Add a trusted access file to connect.", None, move |cx| {
            button(cx, "Import Pairing", import.clone())
        })];
        let local = Self::action(cx, |this, _, cx| this.connect(BackendSelection::OwnedLocal, cx));
        items.push(row("This Computer", "Use the local backend.", None, move |cx| button(cx, "Connect Locally", local.clone())));
        for profile in &self.profiles {
            let identifier = profile.identifier.clone();
            let connect =
                Self::action(cx, move |this, _, cx| this.connect(BackendSelection::Profile { identifier: identifier.clone() }, cx));
            let identifier = profile.identifier.clone();
            let remove = Self::action(cx, move |this, _, cx| {
                let desktop = this.session.read(cx).desktop.clone();
                let id = identifier.clone();
                client::unary(
                    cx,
                    async move { registry::desktop_backend_remove(&registry::Registry::default(), &desktop, id).await },
                    |this, result, cx| this.profiles(result, cx),
                )
                .detach();
            });
            items.push(row(profile.label.clone(), profile.endpoint.clone(), None, move |cx| {
                h_flex().gap_1().child(button(cx, "Connect", connect.clone())).child(button(cx, "Remove", remove.clone()))
            }));
        }
        items.extend([
            self.number(
                ("Connect Timeout", "Time allowed to establish a connection."),
                self.personal.connect_timeout_ms,
                30000,
                ("s", 1000),
                |this, n, cx| this.save(|s| s.connect_timeout_ms = n, cx),
                cx,
            ),
            self.number(
                ("Request Timeout", "Time allowed for a request."),
                self.personal.request_timeout_ms,
                30000,
                ("s", 1000),
                |this, n, cx| this.save(|s| s.request_timeout_ms = n, cx),
                cx,
            ),
        ]);
        items
    }
    pub(super) fn storage(&self, cx: &Context<Self>) -> Vec<SettingItem> {
        let reset = Self::action(cx, |this, w, cx| {
            let paths = this.paths.clone();
            let owner = cx.weak_entity();
            let desktop = this.session.read(cx).desktop.clone();
            let Ok(destination) = native_session::storage_backup_destination(&paths) else {
                this.notice = Some("Local storage is unavailable.".into());
                cx.notify();
                return;
            };
            Confirm {
                title: "Back Up and Reset Local Storage?".into(),
                description: format!("Save {} to {} and start with empty evidence storage.", destination.directory, destination.archive)
                    .into(),
                action: "Back Up and Reset".into(),
                destructive: true,
            }
            .open(w, cx, move |_, cx| {
                let _ = owner.update(cx, |_, cx| {
                    let (paths, desktop, destination) = (paths.clone(), desktop.clone(), destination.clone());
                    client::unary(
                        cx,
                        async move { native_session::backup_reset_local_storage(&paths, &desktop, destination).await },
                        |this, result, cx| {
                            this.notice = Some(
                                if result.is_ok() { "Backup complete. Local storage was reset." } else { "Could not reset local storage." }
                                    .into(),
                            );
                            cx.notify();
                        },
                    )
                    .detach();
                });
            });
        });
        let mut rows = vec![row("Local Storage", self.paths.default_data().display().to_string(), None, move |cx| {
            button(cx, "Back Up and Reset", reset.clone())
        })];
        let sources = self.sources.read(cx);
        let Some(snapshot) = &sources.value else {
            rows.extend(unavailable(sources));
            return rows;
        };
        let Some(value) = &snapshot.value else { return rows };
        for (index, source) in value.sources.iter().enumerate() {
            let change = |move_up: bool| {
                let (value, revision) = (value.clone(), snapshot.revision.clone());
                Self::action(cx, move |this, _, cx| {
                    let Some(host) = this.session.read(cx).client.clone() else { return };
                    let (mut value, revision) = (value.clone(), revision.clone());
                    if move_up {
                        value.sources.swap(index, index - 1);
                        for (priority, source) in value.sources.iter_mut().enumerate() {
                            source.priority = priority as i64;
                        }
                    } else {
                        value.sources[index].enabled = !value.sources[index].enabled;
                    }
                    this.run(
                        async move {
                            host.client()
                                .storage
                                .sources
                                .set_with(
                                    value,
                                    revision,
                                    StorageSourcesSetOptions {
                                        context: context(&host)?,
                                        request_id: None,
                                    },
                                )
                                .await?;
                            Ok(())
                        },
                        cx,
                    );
                })
            };
            let (toggle, up) = (change(false), change(true));
            let enabled = source.enabled;
            let label = dokime_presentation::format::title(&source.identifier);
            rows.push(row(label, format!("Storage source priority {}", index + 1), None, move |cx| {
                h_flex().gap_2().children((index > 0).then(|| button(cx, "Move Up", up.clone()))).child(button(
                    cx,
                    if enabled { "Disable" } else { "Enable" },
                    toggle.clone(),
                ))
            }));
        }
        rows
    }

    pub(super) fn support(&self, cx: &Context<Self>) -> SettingItem {
        let collect = Self::choose(cx, Some("diagnostics.zip"), |host, path| async move {
            use sha2::{Digest, Sha256};
            let mut data = Vec::new();
            let mut name = String::new();
            let mut digest = Vec::new();
            let mut length = 0;
            loop {
                let range = host
                    .client()
                    .status
                    .diagnostics
                    .get_with(name.clone(), data.len() as u64, 262144, StatusDiagnosticsGetOptions { context: context(&host)? })
                    .await?;
                if data.is_empty() {
                    name = range.name.clone();
                    digest = range.sha256.clone();
                    length = range.total_length;
                }
                if range.name != name
                    || range.sha256 != digest
                    || range.total_length != length
                    || length > 33554432
                    || range.data.is_empty()
                    || data.len() as u64 + range.data.len() as u64 > length
                {
                    return Err(tonic::Status::data_loss("Invalid diagnostics range"));
                }
                data.extend(range.data);
                if data.len() as u64 == length {
                    break;
                }
            }
            if Sha256::digest(&data).as_slice() != digest {
                return Err(tonic::Status::data_loss("Archive changed"));
            }
            write_private(path, &data)
        });
        row("Support Bundle", "Collect diagnostics from the connected backend.", None, move |cx| {
            button(cx, "Download Bundle", collect.clone())
        })
    }
}
pub(super) async fn sources(host: Host) -> Result<SourcesGetResponse, tonic::Status> {
    host.client().storage.sources.get_with(StorageSourcesGetOptions { context: context(&host)?, at: None }).await
}
