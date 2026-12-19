// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;
use std::{io::Write, path::Path};

impl Cycle {
    pub(super) fn download(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let Some(h) = self.session.read(cx).client.clone() else { return };
        let subject = api::ReportSubject {
            kind: Some(match id {
                Some(id) => api::report_subject::Kind::Execution(id),
                None => api::report_subject::Kind::Cycle(self.id.clone()),
            }),
        };
        let path = cx.prompt_for_new_path(Path::new("."), Some("Report.html"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = path.await else { return };
            let _ = this.update(cx, |this, cx| {
                if !this.busy.insert("report".into()) {
                    return;
                }
                cx.notify();
                client::unary(
                    cx,
                    async move {
                        download(&h, subject, &path).await?;
                        Ok::<_, Status>(path)
                    },
                    |this, result, cx| {
                        this.busy.remove("report");
                        match result {
                            Ok(path) => cx.reveal_path(&path),
                            Err(e) => this.error = Some(e.message().into()),
                        }
                        cx.notify()
                    },
                )
                .detach()
            });
        })
        .detach()
    }
}

async fn download(h: &host::Session, subject: api::ReportSubject, path: &Path) -> Result<(), Status> {
    let context = data::options(h)?;
    let report = h
        .client()
        .reports
        .create_with(
            subject,
            api::ReportsCreateOptions {
                context: context.clone(),
                ..Default::default()
            },
        )
        .await?;
    let file = report.file.ok_or_else(|| Status::not_found("Report file unavailable"))?;
    let io = |e: std::io::Error| Status::internal(e.to_string());
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new("."))).map_err(io)?;
    let mut offset = 0;
    loop {
        let chunk = h
            .client()
            .files
            .read_with(
                file.clone(),
                offset,
                1048576,
                api::FilesReadOptions {
                    context: context.clone(),
                    ..Default::default()
                },
            )
            .await?;
        if chunk.data.is_empty() || offset + chunk.data.len() as u64 > chunk.total_length {
            return Err(Status::data_loss("Incomplete report"));
        }
        temp.write_all(&chunk.data).map_err(io)?;
        offset += chunk.data.len() as u64;
        if offset == chunk.total_length {
            break;
        }
    }
    temp.persist(path).map_err(|e| io(e.error))?;
    Ok(())
}
