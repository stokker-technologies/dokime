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
use gpui_kit::{assets::IconName, prelude::FluentBuilder as _};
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
    /// The plugin's own Metadata section; plugins built with an SDK before it carry none.
    fn metadata(&self) -> Option<dokime_protocol::model::Metadata> {
        dokime_protocol::model::plugin_metadata(self.entry.description.as_ref()?.declarations.as_ref()?)
    }
    pub fn title(&self) -> String {
        match self.metadata() {
            Some(m) if !m.label.is_empty() => m.label,
            _ => dokime_presentation::format::title(
                &self.entry.description.as_ref().map(|d| d.id.as_str()).unwrap_or(&self.entry.name).replace('.', " "),
            ),
        }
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
    pub(crate) fn failures(&self, cx: &App) -> impl Iterator<Item = (String, Route)> {
        self.plugins
            .read(cx)
            .value
            .iter()
            .flatten()
            .filter(|p| p.entry.failure.is_some() || p.entry.state() == PluginState::Unavailable)
            .map(|p| (p.title(), Route::Plugin { plugin: p.entry.name.clone() }))
    }

    pub(crate) fn plugin_routes(&self, cx: &App) -> impl Iterator<Item = (String, Route)> {
        self.plugin_pages(cx).into_iter().map(|p| (p.title(), Route::Plugin { plugin: p.entry.name.clone() }))
    }

    pub(super) fn plugins(&self, cx: &Context<Self>) -> Vec<SettingItem> {
        let data = self.plugins.read(cx);
        let Some(entries) = &data.value else { return unavailable(data) };
        let Some(host) = self.session.read(cx).client.clone() else { return unavailable(data) };
        if let Some(plugin) = self.plugin.as_ref().and_then(|name| {
            entries.iter().find(|p| p.visible() && (&p.entry.name == name || p.entry.description.as_ref().is_some_and(|d| &d.id == name)))
        }) {
            let back = Self::action(cx, |this, _, cx| {
                this.plugin = None;
                cx.notify()
            });
            let mut rows = vec![row(plugin.title(), "Plugin Settings", None, move |cx| button(cx, "All Plugins", back.clone()))];
            rows.extend(self.plugin(plugin, cx));
            return rows;
        }
        let choose = Self::choose(cx, None, super::install::install);
        let owner = cx.weak_entity();
        // The organization's policy can lock plugins: no installs, upgrades or removals here.
        let managed = !crate::organization::plugin_installs_allowed();
        let title = if entries.is_empty() { "No Plugins Installed" } else { "Install or Update" };
        let mut rows = if managed {
            vec![row("Plugins Managed", "Your organization manages the plugins on this computer.", None, |_| div())]
        } else {
            vec![]
        };
        if !managed {
            rows.push(row(title, "Drop a .dokime archive here or choose one.", None, move |cx| {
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
                    .child(button(cx, "Choose Archive", choose.clone()))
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
            let (restart, remove) = (action(false), action(true));
            // Removing asks first; it uninstalls the plugin and its bundle.
            let title = p.title();
            let remove: RowAction = Rc::new(move |window, cx| {
                let remove = remove.clone();
                crate::components::Confirm {
                    title: format!("Remove {title}?").into(),
                    description: "The plugin is uninstalled from this server. Recorded executions keep their evidence.".into(),
                    action: "Remove".into(),
                    destructive: true,
                }
                .open(window, cx, move |w, cx| remove(w, cx));
            });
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
                Self::action(cx, move |this, _, cx| {
                    this.plugin = Some(name.clone());
                    cx.notify()
                })
            });
            // The switch restarts a plugin, and the plugins folder reinstalls changed bundles, so a
            // restart is offered only to a plugin that failed or went offline.
            let stuck = status == "Failed" || status == "Offline";
            let title = p.title();
            // The plugin's own description leads, then its state and where it runs.
            let description = p.metadata().map(|m| m.description).filter(|d| !d.is_empty());
            let subtitle = description.map_or_else(|| format!("{status} · {source}"), |d| format!("{d} · {status} · {source}"));
            rows.push(row(title, subtitle, None, move |cx| {
                let toggle = toggle.clone();
                h_flex()
                    .items_center()
                    .gap_1()
                    .when(stuck, |row| row.child(icon_button(cx, "Restart", IconName::RotateCcw, restart.clone())))
                    .children(settings.clone().map(|action| icon_button(cx, "Settings", IconName::Settings, action)))
                    .when(!managed, |row| row.child(icon_button(cx, "Remove", IconName::Trash, remove.clone())))
                    .child(div().ml_2().child(
                        Switch::new("enabled").accessibility_label("Enabled").checked(enabled).on_click(move |_, w, cx| toggle(w, cx)),
                    ))
            }));
        }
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
                        |_| div(),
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
                    rows.push(row(m.label.clone(), "", None, move |cx| button(cx, "Run", run.clone())));
                }
            }
        }
        let values = plugin.settings.value.clone().unwrap_or_default();
        for field in &plugin.settings.declarations {
            let Some(default) = &field.default else { continue };
            let current = values.values.get(&field.name).unwrap_or(default);
            let Some(value) = current.value.clone() else { continue };
            let (plugin_name, key, updated, revision, host) =
                (name.clone(), field.name.clone(), values.clone(), plugin.settings.revision.clone(), host.clone());
            let save = move |this: &mut Self, value: SettingValue, cx: &mut Context<Self>| {
                let mut updated = updated.clone();
                updated.values.insert(key.clone(), value);
                let (host, name, values, revision) = (host.clone(), plugin_name.clone(), updated, revision.clone());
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
            let title = field.title.clone();
            let box_key = format!("{name}/{}", field.name);
            let unit = if matches!(current.value, Some(Value::Duration(_))) { "s" } else { "" };
            let control: Box<dyn Fn(&App) -> AnyElement> = if let Value::Flag(on) = value {
                let toggle = Self::action(cx, move |this, _, cx| save(this, SettingValue { value: Some(Value::Flag(!on)) }, cx));
                Box::new(move |_| {
                    Switch::new("flag")
                        .checked(on)
                        .on_click({
                            let toggle = toggle.clone();
                            move |_, w, cx| toggle(w, cx)
                        })
                        .into_any_element()
                })
            } else {
                Box::new(self.inline(box_key, display(&value), unit, move |this, text, cx| {
                    if let Some(value) = parse(&value, &text) {
                        save(this, SettingValue { value: Some(value) }, cx)
                    } else {
                        this.notice = Some("Enter a valid value.".into());
                        cx.notify();
                    }
                }))
            };
            rows.push(row(title, field.description.clone(), reset, move |cx| control(cx)));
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
            rows.push(row(title, if secret.available { "Stored" } else { "Secret required" }, None, move |cx| {
                button(cx, "Edit Secret", edit.clone())
            }));
        }
        rows
    }
}
