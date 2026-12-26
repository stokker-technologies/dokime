// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;
use std::path::Path;

impl Cycle {
    pub(super) fn download(&mut self, id: Option<String>, archive: bool, cx: &mut Context<Self>) {
        let Some(h) = self.session.read(cx).client.clone() else { return };
        let cycle = self.id.clone();
        let key = if archive { "Evidence.zip" } else { "Report.html" };
        let path = cx.prompt_for_new_path(Path::new("."), Some(key));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = path.await else { return };
            let _ = this.update(cx, |this, cx| {
                if !this.busy.insert(key.into()) {
                    return;
                }
                cx.notify();
                client::unary(
                    cx,
                    async move {
                        download(&h, cycle, id, archive, &path).await?;
                        Ok::<_, Status>(path)
                    },
                    move |this, result, cx| {
                        this.busy.remove(key);
                        match result {
                            // A report opens in the default browser; an evidence archive is shown in its folder.
                            Ok(path) if !cfg!(test) && !archive => cx.open_with_system(&path),
                            Ok(path) if !cfg!(test) => cx.reveal_path(&path),
                            Ok(_) => {}
                            Err(e) => this.error = Some(crate::client::reason(&e).to_owned()),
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

async fn download(h: &host::Session, cycle: String, id: Option<String>, archive: bool, path: &Path) -> Result<(), Status> {
    let context = data::options(h)?;
    let file = if archive {
        let subject = api::EvidenceSubject {
            kind: Some(match id {
                Some(id) => api::evidence_subject::Kind::Execution(id),
                None => api::evidence_subject::Kind::Cycle(cycle),
            }),
        };
        h.client()
            .evidence
            .archive_with(
                subject,
                api::EvidenceArchiveOptions {
                    context: context.clone(),
                    ..Default::default()
                },
            )
            .await?
            .file
    } else {
        let subject = api::ReportSubject {
            kind: Some(match id {
                Some(id) => api::report_subject::Kind::Execution(id),
                None => api::report_subject::Kind::Cycle(cycle),
            }),
        };
        h.client()
            .reports
            .create_with(
                subject,
                api::ReportsCreateOptions {
                    context: context.clone(),
                    ..Default::default()
                },
            )
            .await?
            .file
    }
    .ok_or_else(|| Status::not_found("File unavailable"))?;
    crate::artifacts::transfer::save(h, file, path).await
}
