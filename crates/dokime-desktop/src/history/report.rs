// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::History;
use crate::{client, connection::host, library::context};
use dokime_client_internal as api;
use gpui_kit::*;
use std::{io::Write, path::PathBuf};

impl History {
    pub(super) fn save(&mut self, id: String, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(host) = self.session.read(cx).client.clone() else { return };
        let directory = std::env::home_dir().unwrap_or_default();
        let path = cx.prompt_for_new_path(&directory, Some("Execution Report.html"));
        self.saving = true;
        self.message = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let path = path.await;
            let _ = view.update(cx, |this, cx| match path {
                Ok(Ok(Some(path))) => client::unary(cx, download(host, id, path), |this, result, cx| {
                    this.saving = false;
                    this.message = Some(result.unwrap_or_else(|e| e.to_string()));
                    cx.notify()
                })
                .detach(),
                result => {
                    this.saving = false;
                    if !matches!(result, Ok(Ok(None))) {
                        this.message = Some("Could not choose a destination.".into())
                    }
                    cx.notify()
                }
            });
        })
        .detach()
    }
}

async fn download(host: host::Session, id: String, path: PathBuf) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let subject = api::ReportSubject {
        kind: Some(api::report_subject::Kind::Execution(id)),
    };
    let client = host.client();
    let file = client
        .reports
        .create_with(
            subject,
            api::ReportsCreateOptions {
                context: context(&host)?,
                ..Default::default()
            },
        )
        .await?
        .file
        .ok_or("Report unavailable.")?;
    let mut output = tempfile::NamedTempFile::new_in(path.parent().ok_or("Choose a file destination.")?)?;
    let mut offset = 0;
    while offset < file.length {
        let chunk =
            client.files.read_with(file.clone(), offset, 1 << 20, api::FilesReadOptions { context: context(&host)?, at: None }).await?;
        if chunk.data.is_empty()
            || chunk.total_length != file.length
            || chunk.sha256 != file.sha256
            || offset + chunk.data.len() as u64 > file.length
        {
            return Err("Incomplete report download.".into());
        }
        output.write_all(&chunk.data)?;
        offset += chunk.data.len() as u64;
    }
    output.persist(path)?;
    Ok("Report Saved".into())
}
