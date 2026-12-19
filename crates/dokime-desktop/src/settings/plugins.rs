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
    PluginsDeleteOptions, PluginsListOptions, PluginsPagesActOptions, PluginsPagesGetOptions, PluginsRestartOptions,
    PluginsSecretsListOptions, PluginsSetOptions, PluginsSettingsListOptions, PluginsSettingsSetOptions,
};
use gpui_kit::component::h_flex;
use harmos_protocol::{
    host::{PluginEntry, PluginState, PluginValue, plugin_placement::Kind, plugins::SettingsListResponse},
    model::{SettingValue, setting_value::Value},
};
use tonic::Status;

pub(super) struct Plugin {
    entry: PluginEntry,
    settings: SettingsListResponse,
    page: Option<dokime_client_internal::PagesGetResponse>,
    secrets: Vec<dokime_client_internal::SecretRequirement>,
}

impl Plugin {
    pub fn title(&self) -> String {
        dokime_presentation::format::title(
            &self.entry.description.as_ref().map(|d| d.id.as_str()).unwrap_or(&self.entry.name).replace('.', " "),
        )
    }
    pub fn visible(&self) -> bool {
        !self.settings.declarations.is_empty() || self.page.as_ref().is_some_and(|p| p.page.is_some()) || !self.secrets.is_empty()
    }
}

pub(super) async fn read(host: Host) -> Result<Vec<Plugin>, Status> {
    let list = host.client().plugins.list_with(PluginsListOptions { context: context(&host)?, at: None }).await?;
    let mut tasks = tokio::task::JoinSet::new();
    for entry in list.entries {
        let host = host.clone();
        tasks.spawn(async move {
            let api = &host.client().plugins;
            let name = entry.name.clone();
            let (settings, page, secrets) = tokio::join!(
                api.settings.list_with(name.clone(), PluginsSettingsListOptions { at: None, context: context(&host)? }),
                api.pages.get_with(name.clone(), PluginsPagesGetOptions { context: context(&host)? }),
                api.secrets.list_with(PluginsSecretsListOptions {
                    name: Some(name),
                    at: None,
                    context: context(&host)?
                })
            );
            Ok::<_, Status>(Plugin {
                entry,
                settings: settings.unwrap_or_default(),
                page: page.ok(),
                secrets: secrets.unwrap_or_default().secrets,
            })
        });
    }
    let mut plugins = vec![];
    while let Some(plugin) = tasks.join_next().await {
        plugins.push(plugin.map_err(|_| Status::internal("Load plugins"))??);
    }
    plugins.sort_by_key(Plugin::title);
    Ok(plugins)
}

fn display(value: &Value) -> String {
    match value {
        Value::Text(s) => s.clone(),
        Value::Integer(n) => n.to_string(),
        Value::Number(n) => n.to_string(),
        Value::Flag(v) => if *v { "On" } else { "Off" }.into(),
        Value::Duration(d) => format!("{}", d.seconds as f64 + f64::from(d.nanos) * 1e-9),
    }
}
fn parse(value: &Value, text: &str) -> Option<Value> {
    Some(match value {
        Value::Text(_) => Value::Text(text.into()),
        Value::Integer(_) => Value::Integer(text.parse().ok()?),
        Value::Number(_) => Value::Number(text.parse().ok()?),
        Value::Flag(old) => Value::Flag(!old),
        Value::Duration(old) => {
            let mut d = *old;
            let n = text.parse::<f64>().ok()?;
            if !n.is_finite() {
                return None;
            }
            d.seconds = n.trunc() as i64;
            d.nanos = (n.fract() * 1e9).round() as i32;
            Value::Duration(d)
        }
    })
}

impl Settings {
    pub(super) fn plugin_pages<'a>(&self, cx: &'a App) -> Vec<&'a Plugin> {
        self.plugins.read(cx).value.iter().flatten().filter(|p| p.visible()).collect()
    }
    pub(super) fn plugin_index(&self, name: &str, cx: &App) -> usize {
        self.plugin_pages(cx)
            .iter()
            .position(|p| p.entry.name == name || p.entry.description.as_ref().is_some_and(|d| d.id == name))
            .map_or(8, |i| 9 + i)
    }
    pub(super) fn plugins(&self, cx: &Context<Self>) -> Vec<SettingItem> {
        let data = self.plugins.read(cx);
        let Some(entries) = &data.value else { return unavailable(data) };
        let Some(host) = self.session.read(cx).client.clone() else { return unavailable(data) };
        let choose = Self::choose(cx, None, super::install::install);
        let owner = cx.weak_entity();
        let title = if entries.is_empty() { "No Plugins Installed" } else { "Install or Update" };
        let mut rows = vec![row(title, "Drop a .dokime archive here or choose one.", None, move || {
            let owner = owner.clone();
            div()
                .id("plugin-drop")
                .on_drop(move |paths: &ExternalPaths, _, cx| {
                    if let [path] = paths.paths() {
                        let _ = owner.update(cx, |this, cx| {
                            if let Some(host) = this.session.read(cx).client.clone() {
                                this.run(super::install::install(host, path.clone()), cx);
                            }
                        });
                    }
                })
                .child(button("Choose Archive", choose.clone()))
        })];
        if !entries.is_empty() {
            rows.push(SettingItem::render(|_, _, cx| {
                h_flex()
                    .w_full()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(div().flex_1().child("Plugin"))
                    .child(div().w(px(82.)).child("Status"))
                    .child(div().w(px(72.)).child("Enabled"))
                    .child(div().w(px(218.)).text_right().child("Actions"))
            }));
        }
        for p in entries {
            let action = |remove: bool| {
                let (name, revision, host) = (p.entry.name.clone(), p.entry.revision.clone(), host.clone());
                Self::action(cx, move |this, _, cx| {
                    let (name, revision, host) = (name.clone(), revision.clone(), host.clone());
                    this.run(
                        async move {
                            let context = context(&host)?;
                            if remove {
                                host.client().plugins.delete_with(name, revision, PluginsDeleteOptions { context }).await?;
                            } else {
                                host.client().plugins.restart_with(name, revision, PluginsRestartOptions { context }).await?;
                            }
                            Ok(())
                        },
                        cx,
                    );
                })
            };
            let (reload, remove) = (action(false), action(true));
            let enabled = p.entry.value.is_some_and(|v| v.enabled);
            let status = match p.entry.state() {
                _ if p.entry.failure.is_some() => "Failed",
                _ if !enabled => "Disabled",
                PluginState::Ready => "Ready",
                PluginState::Connecting => "Starting",
                PluginState::Offline => "Offline",
                PluginState::Stopping => "Stopping",
                PluginState::Stopped => "Stopped",
                _ => "Failed",
            };
            let placement = match p.entry.placement.as_ref().and_then(|v| v.kind.as_ref()) {
                Some(Kind::Remote(_)) => "Unmanaged",
                _ => "Managed",
            };
            let source = p.entry.description.as_ref().map_or_else(|| placement.to_owned(), |d| format!("{placement} · v{}", d.version));
            let name = p.entry.name.clone();
            let revision = p.entry.revision.clone();
            let client = host.clone();
            let toggle = Self::action(cx, move |this, _, cx| {
                let (client, name, revision) = (client.clone(), name.clone(), revision.clone());
                this.run(
                    async move {
                        client
                            .client()
                            .plugins
                            .set_with(name, PluginValue { enabled: !enabled }, revision, PluginsSetOptions { context: context(&client)? })
                            .await?;
                        Ok(())
                    },
                    cx,
                );
            });
            let settings = p.visible().then(|| {
                let name = p.entry.name.clone();
                Self::action(cx, move |this, w, cx| {
                    let page_ix = this.plugin_index(&name, cx);
                    this.state.update(cx, |state, cx| {
                        state.set_query("", w, cx);
                        state.set_selected_index(SelectIndex { page_ix, group_ix: None }, cx);
                    });
                })
            });
            let title = p.title();
            let keywords = vec![SharedString::from(title.clone()), status.into(), placement.into()];
            rows.push(
                SettingItem::render(move |_, _, cx| {
                    let toggle = toggle.clone();
                    h_flex()
                        .w_full()
                        .child(
                            v_flex()
                                .min_w_0()
                                .flex_1()
                                .child(div().truncate().child(title.clone()))
                                .child(div().text_sm().text_color(cx.theme().muted_foreground).child(source.clone())),
                        )
                        .child(div().w(px(82.)).child(status))
                        .child(div().w(px(72.)).child(Switch::new("enabled").checked(enabled).on_click(move |_, w, cx| toggle(w, cx))))
                        .child(
                            h_flex()
                                .w(px(218.))
                                .justify_end()
                                .gap_1()
                                .children(settings.clone().map(|action| button("Settings", action)))
                                .child(button("Reload", reload.clone()))
                                .child(button("Remove", remove.clone())),
                        )
                })
                .keywords(keywords),
            );
        }
        rows.push(row(
            "Organization Releases",
            "The host does not publish its target yet. Choose a verified archive to update.",
            None,
            div,
        ));
        rows
    }

    pub(super) fn plugin(&self, plugin: &Plugin, cx: &Context<Self>) -> Vec<SettingItem> {
        let mut rows = vec![];
        let Some(host) = self.session.read(cx).client.clone() else { return rows };
        let name = &plugin.entry.name;
        if let Some(reply) = &plugin.page
            && let Some(page) = &reply.page
        {
            for (index, section) in page.sections.iter().enumerate() {
                if let Some(m) = &section.metadata {
                    rows.push(row(
                        m.label.clone(),
                        reply.statuses.get(index).map(|status| status.summary.clone()).unwrap_or_default(),
                        None,
                        div,
                    ));
                }
                for action in &section.actions {
                    let Some(m) = &action.metadata else { continue };
                    let (id, name, host) = (m.identifier.clone(), name.clone(), host.clone());
                    let run = Self::action(cx, move |this, _, cx| {
                        let (id, name, host) = (id.clone(), name.clone(), host.clone());
                        this.run(
                            async move {
                                host.client().plugins.pages.act_with(name, id, PluginsPagesActOptions { context: context(&host)? }).await?;
                                Ok(())
                            },
                            cx,
                        );
                    });
                    rows.push(row(m.label.clone(), "", None, move || button("Run", run.clone())));
                }
            }
        }
        let values = plugin.settings.value.clone().unwrap_or_default();
        for field in &plugin.settings.declarations {
            let Some(default) = &field.default else { continue };
            let current = values.values.get(&field.name).unwrap_or(default);
            let Some(value) = current.value.clone() else { continue };
            let (name, key, updated, revision, host) =
                (name.clone(), field.name.clone(), values.clone(), plugin.settings.revision.clone(), host.clone());
            let save = move |this: &mut Self, value: SettingValue, cx: &mut Context<Self>| {
                let mut updated = updated.clone();
                updated.values.insert(key.clone(), value);
                let (host, name, values, revision) = (host.clone(), name.clone(), updated, revision.clone());
                this.run(
                    async move {
                        host.client()
                            .plugins
                            .settings
                            .set_with(name, values, revision, PluginsSettingsSetOptions { context: context(&host)? })
                            .await?;
                        Ok(())
                    },
                    cx,
                );
            };
            let reset = (default != current).then(|| {
                let default = default.clone();
                let save = save.clone();
                Self::action(cx, move |this, _, cx| save(this, default.clone(), cx))
            });
            let label = display(&value);
            let edit = Self::action(cx, move |this, w, cx| {
                let save = save.clone();
                let value = value.clone();
                if let Value::Flag(v) = value {
                    save(this, SettingValue { value: Some(Value::Flag(!v)) }, cx);
                    return;
                }
                Self::text("Edit Setting", &display(&value), w, cx, move |this, text, cx| {
                    if let Some(value) = parse(&value, &text) {
                        save(this, SettingValue { value: Some(value) }, cx)
                    } else {
                        this.notice = Some("Enter a valid value.".into());
                        cx.notify();
                    }
                });
            });
            let title =
                if matches!(current.value, Some(Value::Duration(_))) { format!("{} [s]", field.title) } else { field.title.clone() };
            let id = SharedString::from(title.clone());
            rows.push(row(title, field.description.clone(), reset, move || {
                let edit = edit.clone();
                component::button::Button::new(id.clone()).label(label.clone()).on_click(move |_, w, cx| edit(w, cx))
            }));
        }
        for secret in &plugin.secrets {
            let Some(metadata) = secret.declaration.as_ref().and_then(|d| d.metadata.clone()) else { continue };
            let title = metadata.label.clone();
            let edit = Self::action(cx, move |this, w, cx| {
                let generation = this.secrets.read(cx).value.as_ref().map(|v| v.generation);
                if let Some(generation) = generation {
                    this.edit_secret(Some(metadata.clone()), generation, w, cx);
                }
            });
            rows.push(row(title, if secret.available { "Stored" } else { "Secret required" }, None, move || {
                button("Edit Secret", edit.clone())
            }));
        }
        rows
    }
}
