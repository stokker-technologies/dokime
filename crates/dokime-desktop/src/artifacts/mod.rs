// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

mod text;
pub(crate) mod transfer;

use crate::{
    client,
    components::empty_state,
    route::Route,
    state::{Change, Projection, Session},
};
use dokime_presentation::artifacts::{self, Folder};
use dokime_sdk::ArtifactMetadata;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    base::TestTextExt,
    component::{
        Sizable, WindowExt,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    *,
};
use std::{collections::HashSet, path::PathBuf, sync::Arc};

struct Listing {
    files: Vec<ArtifactMetadata>,
    writable: bool,
}

pub struct Artifacts {
    pub session: Entity<Session>,
    pub route: Route,
    files: Entity<Projection<Arc<Listing>>>,
    embedded: bool,
    media: bool,
    closed: HashSet<String>,
    status: String,
    opened: Vec<tempfile::TempDir>,
    thumbnails: std::collections::HashMap<String, Entity<Picture>>,
}

impl Artifacts {
    pub fn new(session: Entity<Session>, route: Route, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let Route::Artifacts { execution } = &route else { unreachable!() };
        let id = execution.clone();
        let files = Projection::load(
            &session,
            &[Change::Runtime],
            move |host| {
                let id = id.clone();
                async move {
                    use dokime_client_internal::{ExecutionState, ExecutionsGetOptions};
                    let options = ExecutionsGetOptions {
                        context: crate::document::context(&host)?,
                        ..Default::default()
                    };
                    let (files, detail) =
                        tokio::join!(transfer::list(host.clone(), id.clone()), host.client().executions.get_with(id, options));
                    let writable = detail.ok().and_then(|d| d.execution?.summary).is_some_and(|s| s.state() == ExecutionState::Open);
                    Ok(Arc::new(Listing { files: files?, writable }))
                }
            },
            cx,
        );
        cx.observe(&files, |_, _, cx| cx.notify()).detach();
        Self {
            session,
            route,
            files,
            embedded: false,
            media: false,
            closed: HashSet::new(),
            status: String::new(),
            opened: vec![],
            thumbnails: Default::default(),
        }
    }
    pub(crate) fn embedded(session: Entity<Session>, execution: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut view = Self::new(session, Route::Artifacts { execution }, window, cx);
        view.embedded = true;
        view
    }

    pub(crate) fn empty(&self, cx: &App) -> bool {
        let listing = self.files.read(cx);
        listing.error.is_none() && listing.value.as_ref().is_some_and(|l| l.files.is_empty())
    }

    fn upload(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Route::Artifacts { execution } = &self.route else { return };
        let Some(host) = self.session.read(cx).client.clone() else { return };
        for path in paths {
            self.status = "Uploading…".into();
            client::unary(cx, transfer::upload(host.clone(), execution.clone(), path), |this, result, cx| {
                this.status = match result {
                    Ok(()) => {
                        this.session.update(cx, |s, cx| s.invalidate(Change::Runtime, cx));
                        "Upload Complete".into()
                    }
                    Err(e) => e.message().into(),
                };
                cx.notify();
            })
            .detach();
        }
        cx.notify();
    }

    fn choose(&mut self, cx: &mut Context<Self>) {
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Upload".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = dialog.await {
                let _ = this.update(cx, |this, cx| this.upload(paths, cx));
            }
        })
        .detach();
    }

    fn save(&mut self, file: &ArtifactMetadata, cx: &mut Context<Self>) {
        let Some(host) = self.session.read(cx).client.clone() else { return };
        let id = file.artifact_id.clone();
        let dialog = cx.prompt_for_new_path(std::path::Path::new("."), file.filename.rsplit(['/', '\\']).next());
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = dialog.await {
                let _ = this.update(cx, |this, cx| {
                    this.status = "Downloading…".into();
                    cx.notify();
                    client::unary(cx, async move { transfer::download(host, id, &path).await }, |this, result, cx| {
                        this.status = result.map_or_else(|e| e.message().into(), |_| "Download Complete".into());
                        cx.notify();
                    })
                    .detach();
                });
            }
        })
        .detach();
    }

    fn open(&mut self, file: &ArtifactMetadata, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = self.session.read(cx).client.clone() else { return };
        let id = file.artifact_id.clone();
        let title = artifacts::display_path(&file.filename);
        match artifacts::media_kind(file) {
            None => {
                let viewer = cx.new(|cx| text::Viewer::new(host, id, window, cx));
                window.open_dialog(cx, move |d, _, _| d.centered().title(title.clone()).child(viewer.clone()));
            }
            Some("image") => {
                let image = cx.new(|cx| Picture::new(host, id, false, cx));
                window.open_dialog(cx, move |d, _, _| d.centered().title(title.clone()).child(div().h(px(420.)).child(image.clone())));
            }
            _ => {
                let extension = file.filename.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
                if !matches!(
                    extension.as_str(),
                    "mp4" | "webm" | "mov" | "avi" | "mkv" | "m4v" | "wav" | "mp3" | "ogg" | "oga" | "opus" | "flac" | "m4a" | "aac"
                ) {
                    self.status = "Unsupported Media Type".into();
                    cx.notify();
                    return;
                }
                self.status = "Opening Media…".into();
                cx.notify();
                client::unary(
                    cx,
                    async move {
                        let dir = tempfile::tempdir().map_err(transfer::io)?;
                        let path = dir.path().join(format!("media.{extension}"));
                        transfer::download(host, id, &path).await?;
                        Ok::<_, tonic::Status>((dir, path))
                    },
                    |this, result, cx| {
                        match result {
                            Ok((dir, path)) => {
                                cx.open_with_system(&path);
                                this.opened.push(dir);
                                this.status.clear();
                            }
                            Err(e) => this.status = e.message().into(),
                        }
                        cx.notify();
                    },
                )
                .detach();
            }
        }
    }

    fn row(&self, name: String, file: &ArtifactMetadata, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let open = file.clone();
        let save = file.clone();
        h_flex()
            .id(SharedString::from(file.artifact_id.clone()))
            .gap_3()
            .py_2()
            .child(div().flex_1().truncate().child(name.clone()).test_text(name))
            .child(artifacts::size(file.size_bytes))
            .child(Button::new("open").small().label("Open").on_click(cx.listener(move |this, _, window, cx| this.open(&open, window, cx))))
            .child(
                Button::new("download").small().ghost().label("Download").on_click(cx.listener(move |this, _, _, cx| this.save(&save, cx))),
            )
    }

    fn tree(&self, folder: &Folder<'_>, path: &str, cx: &mut Context<Self>) -> Div {
        let mut list = v_flex().pl_3();
        for (name, sub) in &folder.folders {
            let key = format!("{path}/{name}");
            let closed = self.closed.contains(&key);

            let toggle = key.clone();
            list = list.child(
                div()
                    .id(SharedString::from(key.clone()))
                    .py_2()
                    .cursor_pointer()
                    .child(format!("{}  {}", if closed { "›" } else { "⌄" }, name))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.closed.remove(&toggle) {
                            this.closed.insert(toggle.clone());
                        }
                        cx.notify();
                    })),
            );
            if !closed {
                list = list.child(self.tree(sub, &key, cx));
            }
        }
        list.children(folder.files.iter().map(|(name, file)| self.row(name.clone(), file, cx)))
    }
}

impl Render for Artifacts {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let writable = self.files.read(cx).value.as_ref().is_some_and(|l| l.writable);
        let mut view = v_flex()
            .id("artifacts")
            .w_full()
            .when(!self.embedded, |view| view.h_full().overflow_y_scroll().p_4().child(div().text_xl().child("Artifacts")))
            .gap_3()
            .when(writable, |view| view.on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| this.upload(paths.paths().to_vec(), cx))))
            .child(
                h_flex()
                    .gap_2()
                    .children(["Files", "Media"].into_iter().enumerate().map(|(i, label)| {
                        Button::new(label).label(label).when(self.media != (i == 1), |b| b.ghost()).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.media = i == 1;
                                cx.notify();
                            },
                        ))
                    }))
                    .child(div().flex_1())
                    .when(writable, |row| {
                        row.child(Button::new("upload").label("Upload").on_click(cx.listener(|this, _, _, cx| this.choose(cx))))
                    }),
            )
            .when(!self.status.is_empty(), |view| view.child(self.status.clone().test_text(self.status.clone())));
        let data = self.files.read(cx);
        if let Some(e) = &data.error {
            view = view.child(e.message().to_owned());
        }
        let Some(files) = data.value.clone() else { return if data.loading() { view.child("Loading Artifacts…") } else { view } };
        let (tree, media) = artifacts::tree(&files.files);
        if self.media {
            if media.is_empty() {
                return view.child(empty_state("No Media", "").test_text("No Media"));
            }
            for file in media {
                let mut row = h_flex().gap_3();
                if artifacts::media_kind(file) == Some("image")
                    && let Some(host) = self.session.read(cx).client.clone()
                {
                    let id = file.artifact_id.clone();
                    let image = self.thumbnails.entry(id.clone()).or_insert_with(|| cx.new(|cx| Picture::new(host, id, true, cx))).clone();
                    row = row.child(div().w(px(96.)).h(px(64.)).child(image));
                }
                view = view.child(row.child(div().flex_1().child(self.row(artifacts::display_path(&file.filename), file, cx))));
            }
            view
        } else if tree.folders.is_empty() && tree.files.is_empty() {
            view.child(
                empty_state(
                    "No Files",
                    if writable { "Drop files here to upload them." } else { "No files were attached to this execution." },
                )
                .test_text("No Files"),
            )
        } else {
            view.child(self.tree(&tree, "", cx))
        }
    }
}

struct Picture {
    image: Option<Arc<RenderImage>>,
    error: Option<String>,
    _read: Task<()>,
}

impl Picture {
    fn new(host: crate::connection::host::Session, id: String, thumb: bool, cx: &mut Context<Self>) -> Self {
        let read = client::unary(
            cx,
            async move {
                let dir = tempfile::tempdir().map_err(transfer::io)?;
                let path = dir.path().join("preview");
                transfer::download(host, id, &path).await?;
                let reader = image::ImageReader::open(path).map_err(transfer::io)?.with_guessed_format().map_err(transfer::io)?;
                let image = reader.decode().map_err(|_| tonic::Status::invalid_argument("Preview Unavailable"))?;
                let mut pixels = if thumb { image.thumbnail(192, 128) } else { image.thumbnail(1920, 1080) }.into_rgba8();
                for p in pixels.pixels_mut() {
                    p.0.swap(0, 2);
                }
                Ok::<_, tonic::Status>(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
            },
            |this, result, cx| {
                match result {
                    Ok(image) => this.image = Some(image),
                    Err(e) => this.error = Some(e.message().into()),
                }
                cx.notify();
            },
        );
        Self { image: None, error: None, _read: read }
    }
}
impl Render for Picture {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match &self.image {
            Some(image) => div()
                .size_full()
                .child(img(image.clone()).size_full().object_fit(ObjectFit::Contain))
                .test_text("Image Preview")
                .into_any_element(),
            None => div()
                .child(self.error.clone().unwrap_or_else(|| "Loading…".into()))
                .test_text(self.error.clone().unwrap_or_default())
                .into_any_element(),
        }
    }
}
