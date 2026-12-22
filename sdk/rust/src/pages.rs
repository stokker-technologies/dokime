/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Plugin Settings Pages

/* === Modules === */

/* === Re-Exports === */

pub use crate::wire::model::{PluginActionReply, PluginStatus};

/* === Imports === */

use std::{future::Future, pin::Pin, sync::Arc};

use ::harmos::{Visibility, plugin};

use crate::context::Executions;
use crate::message::Wire;
use crate::operations::{self, Context, Secret};
use crate::wire::model::{Metadata, PluginAction, PluginActionRequest, PluginPage, PluginPageSection, PluginStatusRequest};
use crate::{Result, authoring, operation};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

pub type PageFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + 'a>>;

/* === Structs === */

/// The settings page a plugin composes for itself; the app shows it in place of the generic settings list.
pub struct Page {
    pub sections: Vec<PageSection>,
}

/// One titled group on a page: the declared settings and secrets it names, its buttons and an optional status line.
pub struct PageSection {
    pub label: String,
    pub description: String,
    /// Identifiers of the plugin's declared settings shown here.
    pub settings: Vec<String>,
    /// The plugin's declared secrets shown here.
    pub secrets: Vec<Secret>,
    pub actions: Vec<PageAction>,
    pub status: Option<Arc<dyn Status>>,
}

/// A button on a page; the app reloads the page after it runs.
pub struct PageAction {
    pub label: String,
    pub description: String,
    pub run: Arc<dyn Act>,
}

/* === Enums === */

/* === Traits === */

/// What a page button does; its reply may ask the app to open a link or show a message.
pub trait Act: Send + Sync + 'static {
    fn act<'a>(&'a self, context: &'a Context) -> PageFuture<'a, PluginActionReply>;
}

/// One line describing a section's state, such as who is signed in.
pub trait Status: Send + Sync + 'static {
    fn status<'a>(&'a self, context: &'a Context) -> PageFuture<'a, PluginStatus>;
}

/* === Implementations === */

impl PageSection {
    /// A section with only a label; compose the rest with `..PageSection::new(label)`.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            description: String::new(),
            settings: Vec::new(),
            secrets: Vec::new(),
            actions: Vec::new(),
            status: None,
        }
    }
}

impl Page {
    pub(crate) fn register(self, plugin_id: &str, shared: Executions, mut inner: plugin::Plugin) -> Result<plugin::Plugin> {
        let mut page = PluginPage::default();
        for (index, section) in self.sections.into_iter().enumerate() {
            let mut declared = PluginPageSection {
                metadata: Some(Metadata {
                    identifier: authoring::plugin_member(plugin_id, &format!("page.{index}")),
                    label: section.label,
                    description: section.description,
                    ..Default::default()
                }),
                settings: section.settings,
                secrets: section.secrets.iter().map(|secret| secret.identifier.into()).collect(),
                ..Default::default()
            };
            if let Some(status) = section.status {
                declared.status = authoring::plugin_member(plugin_id, &format!("page.{index}.status"));
                let (executions, identifier) = (shared.clone(), declared.status.clone());
                inner = inner.register(|registrar| {
                    registrar.register(operation::wire(
                        identifier,
                        Visibility::Protected,
                        async move |transport: &plugin::Context, Wire(_): Wire<PluginStatusRequest>| {
                            Ok(Wire(status.status(&operations::Context::invocation(transport, &executions)?).await?))
                        },
                    ))
                })?;
            }
            for (number, action) in section.actions.into_iter().enumerate() {
                let identifier = authoring::plugin_member(plugin_id, &format!("page.{index}.action.{number}"));
                declared.actions.push(PluginAction {
                    metadata: Some(Metadata {
                        identifier: identifier.clone(),
                        label: action.label,
                        description: action.description,
                        ..Default::default()
                    }),
                    operation: identifier.clone(),
                });
                let (run, executions) = (action.run, shared.clone());
                inner = inner.register(|registrar| {
                    registrar.register(operation::wire(
                        identifier,
                        Visibility::Protected,
                        async move |transport: &plugin::Context, Wire(_): Wire<PluginActionRequest>| {
                            Ok(Wire(run.act(&operations::Context::invocation(transport, &executions)?).await?))
                        },
                    ))
                })?;
            }
            page.sections.push(declared);
        }
        inner.register(|registrar| registrar.register(plugin::Contribution(Wire(page))))
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
