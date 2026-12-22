// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! A template's file parameters: each keeps its default until a file is uploaded in its place.

use super::label;
use crate::{artifacts::transfer, client, connection::host, state::Session};
use component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};
use dokime_client_internal::{FilesDefaultOptions, RegisteredSelectionParametersEntry, SelectionValues};
use dokime_presentation::format;
use dokime_sdk::{FileSource, FileValue, Parameter, Value, parameter_expression, value::Kind};
use gpui_kit::{
    assets::IconName,
    base::{TestSupportExt, TestTextExt},
    prelude::FluentBuilder,
    *,
};
use harmos_protocol::model::FileReference;
use std::path::{Path, PathBuf};
use tonic::Status;

pub(crate) struct Files {
    session: Entity<Session>,
    suite: String,
    template: String,
    rows: Vec<Row>,
}

struct Row {
    parameter: Parameter,
    uploaded: Option<FileValue>,
    uploading: bool,
    error: Option<String>,
}

impl Row {
    fn identifier(&self) -> &str {
        self.parameter.metadata.as_ref().map_or("", |m| &m.identifier)
    }
    fn default(&self) -> Option<&FileValue> {
        match self.parameter.expression.as_ref()?.kind.as_ref()? {
            parameter_expression::Kind::Literal(Value { kind: Some(Kind::File(file)) }) => Some(file),
            _ => None,
        }
    }
    fn file(&self) -> Option<&FileValue> {
        self.uploaded.as_ref().or_else(|| self.default())
    }
}

impl Files {
    pub(crate) fn new(session: Entity<Session>, suite: String, template: String, parameters: impl Iterator<Item = Parameter>) -> Self {
        let rows = parameters
            .map(|parameter| Row {
                parameter,
                uploaded: None,
                uploading: false,
                error: None,
            })
            .collect();
        Self { session, suite, template, rows }
    }
    pub(crate) fn parameters(&self) -> impl Iterator<Item = &Parameter> {
        self.rows.iter().map(|row| &row.parameter)
    }
    pub(crate) fn changed(&self, index: usize) -> bool {
        self.rows.get(index).is_some_and(|row| row.uploaded.is_some())
    }
    pub(crate) fn uploading(&self) -> bool {
        self.rows.iter().any(|row| row.uploading)
    }
    /// Only uploads are sent; the host resolves the default of every file left out.
    pub(crate) fn values(&self) -> Result<Vec<RegisteredSelectionParametersEntry>, String> {
        let mut entries = vec![];
        for row in &self.rows {
            if let Some(file) = &row.uploaded {
                entries.push(RegisteredSelectionParametersEntry {
                    key: row.identifier().into(),
                    value: Some(SelectionValues {
                        values: vec![Value { kind: Some(Kind::File(file.clone())) }],
                    }),
                });
            } else if row.parameter.required && row.default().is_none() {
                return Err(format!("Upload {}.", label(&row.parameter)));
            }
        }
        Ok(entries)
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Upload".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = dialog.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| this.upload(index, path, cx));
            }
        })
        .detach();
    }
    pub(super) fn upload(&mut self, index: usize, path: PathBuf, cx: &mut Context<Self>) {
        let Some(host) = self.session.read(cx).client.clone() else { return };
        let row = &mut self.rows[index];
        row.uploading = true;
        row.error = None;
        cx.notify();
        let media_type = media_type(&path, &row.parameter.media_types);
        let call = async move {
            let file = transfer::publish(&host, None, &media_type, &path).await?;
            Ok::<_, Status>(FileValue {
                name: transfer::filename(&path)?.into(),
                sha256: file.sha256.clone(),
                size_bytes: file.length,
                media_type,
                source: FileSource::Uploaded as i32,
                file: Some(file),
            })
        };
        client::unary(cx, call, move |this, result, cx| {
            let row = &mut this.rows[index];
            row.uploading = false;
            match result {
                Ok(file) => row.uploaded = Some(file),
                Err(e) => row.error = Some(crate::client::reason(&e).into()),
            }
            cx.notify()
        })
        .detach()
    }
    pub(super) fn reset(&mut self, index: usize, cx: &mut Context<Self>) {
        let row = &mut self.rows[index];
        row.uploaded = None;
        row.error = None;
        cx.notify()
    }
    fn download(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(host) = self.session.read(cx).client.clone() else { return };
        let row = &self.rows[index];
        let Some(file) = row.file() else { return };
        let source = match &file.file {
            Some(stored) => Source::Stored(stored.clone()),
            None => Source::Default {
                suite: self.suite.clone(),
                template: self.template.clone(),
                parameter: row.identifier().into(),
            },
        };
        let name = file.name.clone();
        download(host, source, &name, cx, move |this, result, cx| {
            this.rows[index].error = result.err().map(|e| crate::client::reason(&e).into());
            cx.notify()
        })
    }

    /// One row per file: its label, the file it holds, and what can be done with it.
    pub(crate) fn render(this: &Entity<Self>, shown: &[usize], error: Option<(&str, &str)>, busy: bool, cx: &App) -> Div {
        let theme = cx.theme();
        let files = this.read(cx);
        v_flex().gap_4().children(shown.iter().filter_map(|&i| files.rows.get(i).map(|row| (i, row))).map(|(i, row)| {
            let detail: SharedString = match row.file() {
                _ if row.uploading => "Uploading…".into(),
                Some(file) => format::file(file).into(),
                None if row.parameter.required => "Required".into(),
                None => "Optional".into(),
            };
            let error = row.error.as_deref().or_else(|| error.filter(|(id, _)| *id == row.identifier()).map(|(_, e)| e));
            let action = |id: &'static str, name: &'static str, icon: IconName, run: fn(&mut Self, usize, &mut Context<Self>)| {
                let this = this.clone();
                Button::new((id, i))
                    .min_h(crate::settings_page::control_height(cx))
                    .small()
                    .ghost()
                    .icon(icon)
                    .label(name)
                    .disabled(busy || row.uploading)
                    .on_click(move |_, _, cx| this.update(cx, |this, cx| run(this, i, cx)))
            };
            h_flex()
                .id(SharedString::from(format!("file-{}", row.identifier())))
                .gap_3()
                .items_center()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(div().text_sm().child(label(&row.parameter)))
                        .child(div().text_sm().truncate().text_color(theme.muted_foreground).child(detail.clone()).test_text(detail))
                        .children(error.map(|e| div().text_sm().text_color(theme.danger).child(e.to_owned()))),
                )
                .child(
                    h_flex()
                        .flex_none()
                        .gap_1()
                        .child(action("upload", "Upload", IconName::Upload, Self::choose))
                        .when(row.file().is_some(), |d| d.child(action("download", "Download", IconName::Download, Self::download)))
                        .when(row.uploaded.is_some(), |d| d.child(action("reset-file", "Reset", IconName::Undo2, Self::reset))),
                )
                .test_support()
        }))
    }
}

/// The type a file's extension stands for. One it says nothing about takes the type the parameter
/// asks for, since the person chose the file for that parameter.
fn media_type(path: &Path, allowed: &[String]) -> String {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("xml")) {
        return "application/xml".into();
    }
    match mime_guess::from_path(path).first() {
        Some(guess) => guess.to_string(),
        None => allowed.iter().find(|t| !t.ends_with("/*")).cloned().unwrap_or_else(|| "application/octet-stream".into()),
    }
}

pub(crate) enum Source {
    Stored(FileReference),
    Default { suite: String, template: String, parameter: String },
}

impl Source {
    async fn reference(self, host: &host::Session) -> Result<FileReference, Status> {
        match self {
            Self::Stored(file) => Ok(file),
            Self::Default { suite, template, parameter } => {
                let options = FilesDefaultOptions { context: crate::library::context(host)? };
                host.client().files.default_with(suite, template, parameter, options).await
            }
        }
    }
}

/// Ask where to save a file input, save it there and show it in its folder.
pub(crate) fn download<T: 'static>(
    host: host::Session, source: Source, name: &str, cx: &mut Context<T>,
    done: impl FnOnce(&mut T, Result<(), Status>, &mut Context<T>) + 'static,
) {
    let dialog = cx.prompt_for_new_path(Path::new("."), Some(name));
    cx.spawn(async move |this, cx| {
        let Ok(Ok(Some(path))) = dialog.await else { return };
        let _ = this.update(cx, |_, cx| {
            let call = async move {
                transfer::save(&host, source.reference(&host).await?, &path).await?;
                Ok::<_, Status>(path)
            };
            client::unary(cx, call, move |this, result, cx| {
                if let Ok(path) = &result
                    && !cfg!(test)
                {
                    cx.reveal_path(path)
                }
                done(this, result.map(drop), cx)
            })
            .detach()
        });
    })
    .detach()
}

#[cfg(test)]
mod tests;
