// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! The interface AI assistants use, which this app runs beside its windows for the host it is connected to.

use super::*;
use dokime_mcp::{Connected, Host, Key, Server};
use serde::{Deserialize, Serialize};
use std::{io, path::PathBuf, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Assistants {
    pub enabled: bool,
    pub port: u16,
}

impl Default for Assistants {
    fn default() -> Self {
        // Tests Run Side by Side, So Each Takes a Free Port
        Self {
            enabled: true,
            port: if cfg!(test) { 0 } else { 7338 },
        }
    }
}

/// Runs the interface the settings ask for.
pub(super) struct Interface {
    key: PathBuf,
    connected: Connected,
    applied: Option<Assistants>,
    running: Option<Running>,
    error: Option<String>,
    task: Option<Task<()>>,
}

struct Running {
    server: Server,
    key: Key,
}

impl Interface {
    pub(super) fn new(paths: &ApplicationPaths, transport: ConnectionSession) -> Self {
        let connected = move || {
            let session = transport.lease(&transport.status().generation).ok()?.client();
            Some(Host {
                client: session.client().clone(),
                context: session.call_options().ok()?,
            })
        };
        Self {
            key: paths.root.join("mcp.key"),
            connected: Arc::new(connected),
            applied: None,
            running: None,
            error: None,
            task: None,
        }
    }

    pub(super) fn configure(&mut self, settings: Assistants, cx: &mut Context<Self>) {
        // A Change While One Is Being Applied Waits for It, So Two Servers Never Compete for the Port
        if self.task.is_some() || self.applied == Some(settings) {
            return;
        }
        self.applied = Some(settings);
        let (previous, key, connected) = (self.running.take(), self.key.clone(), self.connected.clone());
        let work = async move {
            if let Some(previous) = previous {
                previous.server.close().await?;
            }
            if !settings.enabled {
                return Ok(None);
            }
            let key = Key::load(&key, registry::create_private)?;
            let server = Server::start(settings.port, key.clone(), connected).await?;
            io::Result::Ok(Some(Running { server, key }))
        };
        self.task = Some(client::unary(cx, work, move |this, result, cx| {
            this.task = None;
            this.error = result.as_ref().err().map(|error| match error.kind() {
                io::ErrorKind::AddrInUse => format!("Port {} is in use. Choose another one.", settings.port),
                _ => format!("Could not start. {error}"),
            });
            if let Err(error) = &result {
                tracing::warn!(%error, port = settings.port, "Start the assistant interface");
            }
            this.running = result.ok().flatten();
            cx.notify();
        }));
    }
}

impl Running {
    /// The server entry MCP clients keep in their configuration.
    fn setup(&self) -> String {
        let entry = serde_json::json!({"mcpServers": {"dokime": {
            "type": "http", "url": self.server.url(), "headers": {"Authorization": self.key.authorization()},
        }}});
        serde_json::to_string_pretty(&entry).expect("a JSON object has text")
    }
}

impl Settings {
    pub(super) fn assistants(&self, cx: &Context<Self>) -> Vec<SettingItem> {
        let Assistants { enabled, port } = self.personal.assistants;
        let default = Assistants::default();
        let interface = self.interface.read(cx);
        let toggle = Self::action(cx, move |this, _, cx| this.save(|p| p.assistants.enabled = !enabled, cx));
        let status = interface.error.clone().unwrap_or_else(|| "Let AI assistants on this computer run tests and read evidence.".into());
        let access = row("Assistant Access", status, (enabled != default.enabled).then(|| toggle.clone()), move |_| {
            let toggle = toggle.clone();
            Switch::new("assistants-enabled").checked(enabled).on_click(move |_, w, cx| toggle(w, cx))
        });
        let mut rows = vec![also_found_by(access, &["mcp", "ai", "agent"])];
        if !enabled {
            return rows;
        }
        let change = |this: &mut Self, port: u16, cx: &mut Context<Self>| this.save(|p| p.assistants.port = port, cx);
        let reset = (port != default.port).then(|| Self::action(cx, move |this, _, cx| change(this, default.port, cx)));
        let control = self.inline("Assistant Port", port.to_string(), "", move |this, text, cx| match text.parse() {
            Ok(port) if port > 0 => change(this, port, cx),
            _ => {
                this.notice = Some("Enter a port from 1 to 65535.".into());
                cx.notify();
            }
        });
        rows.push(row("Assistant Port", "Clients need the new setup after a change.", reset, control));
        if let Some(running) = &interface.running {
            let setup = running.setup();
            let copy = Self::action(cx, move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(setup.clone())));
            rows.push(row(
                "Client Setup",
                "Add it to your assistant's MCP servers. It holds a private key, so do not share it.",
                None,
                move |cx| button(cx, "Copy Setup", copy.clone()),
            ));
        }
        rows
    }
}
