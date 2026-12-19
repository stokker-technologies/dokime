// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

#[cfg(test)]
mod tests;
mod text;
pub(crate) mod transfer;
mod tree;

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
    assets::IconName,
    base::TestTextExt,
    component::{
        ActiveTheme, Selectable, WindowExt,
        button::{Button, ButtonVariants},
        h_flex,
        notification::Notification,
        v_flex,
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
    selected: Option<String>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    window: AnyWindowHandle,
    opened: Vec<tempfile::TempDir>,
    thumbnails: std::collections::HashMap<String, Entity<Picture>>,
}

impl Artifacts {
    pub fn new(session: Entity<Session>, route: Route, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
            selected: None,
            focus: cx.focus_handle().tab_stop(true),
            scroll: Default::default(),
            window: window.window_handle(),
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

    fn notify_transfer(&self, name: String, note: Notification, cx: &mut Context<Self>) {
        let window = self.window;
        cx.defer(move |cx| {
            let _ = window
                .update(cx, |_, window, cx| window.push_notification(note.title(name.clone()).id1::<Self>(SharedString::from(name)), cx));
        });
    }

    fn upload(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Route::Artifacts { execution } = &self.route else { return };
        let Some(host) = self.session.read(cx).client.clone() else { return };
        for path in paths {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            self.notify_transfer(name.clone(), Notification::info("Uploading…").autohide(false), cx);
            client::unary(cx, transfer::upload(host.clone(), execution.clone(), path), move |this, result, cx| {
                let note = match result {
                    Ok(()) => {
                        this.session.update(cx, |s, cx| s.invalidate(Change::Runtime, cx));
                        Notification::success("Upload Complete")
                    }
                    Err(e) => Notification::error(e.message().to_owned()),
                };
                this.notify_transfer(name, note, cx);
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
        let name = artifacts::display_path(&file.filename);
        let dialog = cx.prompt_for_new_path(std::path::Path::new("."), file.filename.rsplit(['/', '\\']).next());
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = dialog.await {
                let _ = this.update(cx, |this, cx| {
                    this.notify_transfer(name.clone(), Notification::info("Downloading…").autohide(false), cx);
                    cx.notify();
                    client::unary(cx, async move { transfer::download(host, id, &path).await }, move |this, result, cx| {
                        this.notify_transfer(
                            name,
                            result.map_or_else(
                                |e| Notification::error(e.message().to_owned()),
                                |_| Notification::success("Download Complete"),
                            ),
                            cx,
                        );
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
        let owner = cx.weak_entity();
        let file = file.clone();
        let viewer: AnyView = match artifacts::media_kind(&file) {
            None => cx.new(|cx| text::Viewer::new(host, &file, window, cx)).into(),
            Some("image") => cx.new(|cx| Picture::new(host, id, false, cx)).into(),
            _ => return self.external(&file, cx),
        };
        Self::panel(owner, file, viewer, window, cx);
    }

    fn panel(owner: WeakEntity<Self>, file: ArtifactMetadata, viewer: AnyView, window: &mut Window, cx: &mut App) {
        let title = artifacts::display_path(&file.filename);
        window.open_dialog(cx, move |d, window, cx| {
            let size = window.viewport_size();
            let scale = if size.width <= px(850.) { 1. } else { 0.9 };
            let owner = owner.clone();
            let file = file.clone();
            d.centered().close_button(false).p_0().w(size.width * scale).child(
                v_flex()
                    .h((size.height * scale).min(size.height - px(40.)))
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .px_3()
                            .gap_1()
                            .flex_shrink_0()
                            .child(div().flex_1().truncate().font_weight(FontWeight::SEMIBOLD).child(title.clone()))
                            .child(tool(cx, "save-view", "Download", IconName::Download).on_click(move |_, _, cx| {
                                let _ = owner.update(cx, |this, cx| this.save(&file, cx));
                            }))
                            .child(tool(cx, "close-view", "Close", IconName::X).on_click(|_, w, cx| w.close_dialog(cx))),
                    )
                    .child(div().flex_1().min_h_0().child(viewer.clone())),
            )
        });
    }

    fn external(&mut self, file: &ArtifactMetadata, cx: &mut Context<Self>) {
        let Some(host) = self.session.read(cx).client.clone() else { return };
        let id = file.artifact_id.clone();
        let Some(extension) = external_extension(file) else { return };
        let name = artifacts::display_path(&file.filename);
        self.notify_transfer(name.clone(), Notification::info("Opening Externally…").autohide(false), cx);
        client::unary(
            cx,
            async move {
                let dir = tempfile::tempdir().map_err(transfer::io)?;
                let path = dir.path().join(format!("media.{extension}"));
                transfer::download(host, id, &path).await?;
                Ok::<_, tonic::Status>((dir, path))
            },
            move |this, result, cx| {
                match result {
                    Ok((dir, path)) => {
                        cx.open_with_system(&path);
                        this.opened.push(dir);
                        this.notify_transfer(name, Notification::success("Opened Externally"), cx);
                    }
                    Err(e) => this.notify_transfer(name, Notification::error(e.message().to_owned()), cx),
                }
                cx.notify();
            },
        )
        .detach();
    }
}

fn external_extension(file: &ArtifactMetadata) -> Option<String> {
    let ext = file.filename.rsplit_once('.')?.1.to_ascii_lowercase();
    const SAFE: &[&str] = &[
        "txt", "log", "csv", "json", "md", "png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff", "mp4", "webm", "mov", "avi", "mkv",
        "m4v", "wav", "mp3", "ogg", "oga", "opus", "flac", "m4a", "aac",
    ];
    SAFE.contains(&ext.as_str()).then_some(ext)
}

fn tool(cx: &App, id: &'static str, label: &'static str, icon: IconName) -> Button {
    Button::new(id).ghost().size(crate::settings_page::control_height(cx)).icon(icon).accessibility_label(label).tooltip(label)
}

struct Picture {
    thumb: bool,
    zoom: Option<f32>,
    dark: bool,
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
                let mut pixels = if thumb { image.thumbnail(192, 128) } else { image }.into_rgba8();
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
        Self {
            thumb,
            zoom: None,
            dark: cx.theme().is_dark(),
            image: None,
            error: None,
            _read: read,
        }
    }
}
impl Render for Picture {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(image) = self.image.clone() else {
            let message = self.error.clone().unwrap_or_else(|| "Loading…".into());
            return div().p_3().child(message.clone()).test_text(message).into_any_element();
        };
        let mut view = v_flex().size_full();
        if !self.thumb {
            view = view.child(
                h_flex()
                    .gap_1()
                    .px_3()
                    .pb_2()
                    .flex_shrink_0()
                    .child(tool(cx, "fit", "Fit", IconName::Maximize2).selected(self.zoom.is_none()).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.zoom = None;
                            cx.notify()
                        },
                    )))
                    .child(tool(cx, "actual", "Actual Size", IconName::Scan).selected(self.zoom == Some(1.)).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.zoom = Some(1.);
                            cx.notify()
                        },
                    )))
                    .children([("minus", "Zoom Out", IconName::ZoomOut, 0.8), ("plus", "Zoom In", IconName::ZoomIn, 1.25)].into_iter().map(
                        |(id, label, icon, factor)| {
                            tool(cx, id, label, icon).on_click(cx.listener(move |this, _, _, cx| {
                                this.zoom = Some((this.zoom.unwrap_or(1.) * factor).clamp(0.05, 16.));
                                cx.notify()
                            }))
                        },
                    ))
                    .child(self.zoom.map_or("Fit".to_owned(), |z| format!("{:.0}%", z * 100.)))
                    .child(div().flex_1())
                    .child(tool(cx, "background", "Switch Background", if self.dark { IconName::Sun } else { IconName::Moon }).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.dark = !this.dark;
                            cx.notify()
                        }),
                    )),
            );
        }
        let size = image.size(0);
        view.child(
            div()
                .id("picture")
                .flex_1()
                .min_h_0()
                .overflow_scroll()
                .when(!self.thumb, |d| d.bg(if self.dark { black() } else { white() }))
                .child(img(image).object_fit(ObjectFit::Contain).map(|i| match self.zoom {
                    None => i.size_full(),
                    Some(z) => i.w(px(u32::from(size.width) as f32 * z)).h(px(u32::from(size.height) as f32 * z)).flex_shrink_0(),
                })),
        )
        .test_text("Image Preview")
        .into_any_element()
    }
}
