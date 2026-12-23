// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

mod folders;
#[cfg(test)]
mod tests;
mod text;
pub(crate) mod transfer;
mod tree;

use crate::{
    client,
    state::{Change, Projection, Session},
};
use component::scroll::ScrollableElement as _;
use dokime_presentation::artifacts::{self, Folder};
use dokime_sdk::{ArtifactMetadata, EvidenceScope};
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
use std::{collections::HashSet, path::PathBuf, rc::Rc, sync::Arc};

struct Listing {
    files: Vec<ArtifactMetadata>,
    writable: bool,
}

pub struct Artifacts {
    pub session: Entity<Session>,
    execution: Option<String>,
    files: Entity<Projection<Arc<Listing>>>,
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
    pub fn new(session: Entity<Session>, scope: EvidenceScope, window: AnyWindowHandle, cx: &mut Context<Self>) -> Self {
        let execution = scope.execution_id.clone();
        let files = Projection::load(
            &session,
            &[Change::Runtime],
            move |host| {
                let scope = scope.clone();
                async move {
                    use dokime_client_internal::{ExecutionState, ExecutionsGetOptions};
                    let writable = async {
                        let id = scope.execution_id.as_ref()?;
                        let options = ExecutionsGetOptions {
                            context: crate::document::context(&host).ok()?,
                            ..Default::default()
                        };
                        host.client().executions.get_with(id, options).await.ok()?.execution?.summary
                    };
                    let (files, detail) = tokio::join!(transfer::list(&host, &scope), writable);
                    let writable = detail.is_some_and(|s| s.state() == ExecutionState::Open);
                    Ok(Arc::new(Listing { files: files?, writable }))
                }
            },
            cx,
        );
        cx.observe(&files, |_, _, cx| cx.notify()).detach();
        Self {
            session,
            execution,
            files,
            media: false,
            closed: HashSet::new(),
            selected: None,
            focus: cx.focus_handle().tab_stop(true),
            scroll: Default::default(),
            window,
            opened: vec![],
            thumbnails: Default::default(),
        }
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

    fn upload(&mut self, folder: &str, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(execution) = &self.execution else { return };
        let Some(host) = self.session.read(cx).client.clone() else { return };
        for path in paths {
            let name = folders::join(folder, &path.file_name().unwrap_or_default().to_string_lossy());
            self.notify_transfer(name.clone(), Notification::info("Uploading…").autohide(false), cx);
            client::unary(cx, transfer::upload(host.clone(), execution.clone(), folder.to_owned(), path), move |this, result, cx| {
                let note = match result {
                    Ok(()) => {
                        this.session.update(cx, |s, cx| s.invalidate(Change::Runtime, cx));
                        Notification::success("Upload Complete")
                    }
                    Err(e) => Notification::error(crate::client::reason(&e).to_owned()),
                };
                this.notify_transfer(name, note, cx);
                cx.notify();
            })
            .detach();
        }
        cx.notify();
    }

    fn choose(&mut self, cx: &mut Context<Self>) {
        let folder = self.folder(cx);
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Upload".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = dialog.await {
                let _ = this.update(cx, |this, cx| this.upload(&folder, paths, cx));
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
                                |e| Notification::error(crate::client::reason(&e).to_owned()),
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
        let source = file.clone();
        let header = Header::new(artifacts::titled(artifacts::display_path(&file.filename), file), move |cx| {
            let _ = owner.update(cx, |this, cx| this.save(&source, cx));
        });
        let viewer: AnyView = match artifacts::media_kind(file) {
            None => cx.new(|cx| text::Viewer::new(host, file, header, window, cx)).into(),
            Some("image") => cx.new(|cx| Picture::new(host, id, Some(header), cx)).into(),
            _ => return self.external(file, cx),
        };
        Self::panel(viewer, window, cx);
    }

    fn panel(viewer: AnyView, window: &mut Window, cx: &mut App) {
        window.open_dialog(cx, move |d, window, _| {
            let size = window.viewport_size();
            let scale = if size.width <= px(850.) { 1. } else { 0.9 };
            let height = (size.height * scale).min(size.height - px(40.));
            d.centered().close_button(false).w(size.width * scale).child(div().h(height).child(viewer.clone()))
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
                    Err(e) => this.notify_transfer(name, Notification::error(crate::client::reason(&e).to_owned()), cx),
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

/// The one row over an opened file: its name and state, the viewer's own tools centred, then its
/// actions with Download and Close. In a narrow window the tools take a row of their own.
struct Header {
    title: SharedString,
    save: Rc<dyn Fn(&mut App)>,
}

impl Header {
    fn new(title: impl Into<SharedString>, save: impl Fn(&mut App) + 'static) -> Self {
        Self { title: title.into(), save: Rc::new(save) }
    }

    fn render(&self, status: Option<AnyElement>, tools: Div, actions: Vec<AnyElement>, window: &Window, cx: &App) -> Div {
        let title = self.title.clone();
        let save = self.save.clone();
        let name = h_flex()
            .flex_1()
            .min_w_0()
            .gap_3()
            .items_baseline()
            .child(
                div()
                    .id("file-name")
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title.clone())
                    .tooltip(move |w, cx| component::tooltip::Tooltip::new(title.clone()).build(w, cx))
                    .test_support(),
            )
            .children(status.map(|status| div().flex_none().child(status)));
        let actions = h_flex()
            .flex_none()
            .gap_1()
            .children(actions)
            .child(tool(cx, "save-view", "Download", IconName::Download).on_click(move |_, _, cx| save(cx)))
            .child(tool(cx, "close-view", "Close", IconName::X).on_click(|_, w, cx| w.close_dialog(cx)));
        if window.viewport_size().width < window.rem_size() * 76. {
            return v_flex().flex_none().gap_2().child(h_flex().gap_3().child(name).child(actions)).child(tools);
        }
        // Equal sides keep the tools centred whatever the name and actions measure.
        h_flex()
            .flex_none()
            .gap_4()
            .child(name)
            .child(tools.w(rems(28.)).flex_none())
            .child(h_flex().flex_1().min_w_0().justify_end().child(actions))
    }
}

struct Picture {
    /// Absent for a thumbnail, which has no controls.
    header: Option<Header>,
    zoom: Option<f32>,
    dark: bool,
    image: Option<Arc<RenderImage>>,
    error: Option<String>,
    _read: Task<()>,
}

impl Picture {
    fn new(host: crate::connection::host::Session, id: String, header: Option<Header>, cx: &mut Context<Self>) -> Self {
        let thumb = header.is_none();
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
                    Err(e) => this.error = Some(crate::client::reason(&e).into()),
                }
                cx.notify();
            },
        );
        Self {
            header,
            zoom: None,
            dark: cx.theme().is_dark(),
            image: None,
            error: None,
            _read: read,
        }
    }
}
impl Render for Picture {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = self.header.as_ref().map(|header| {
            let zoom = |id, label, icon, to: fn(Option<f32>) -> Option<f32>| {
                tool(cx, id, label, icon).on_click(cx.listener(move |this, _, _, cx| {
                    this.zoom = to(this.zoom);
                    cx.notify()
                }))
            };
            let tools = h_flex()
                .gap_1()
                .justify_center()
                .child(zoom("fit", "Fit", IconName::Maximize2, |_| None).selected(self.zoom.is_none()))
                .child(zoom("actual", "Actual Size", IconName::Scan, |_| Some(1.)).selected(self.zoom == Some(1.)))
                .child(zoom("minus", "Zoom Out", IconName::ZoomOut, |z| Some((z.unwrap_or(1.) * 0.8).clamp(0.05, 16.))))
                .child(zoom("plus", "Zoom In", IconName::ZoomIn, |z| Some((z.unwrap_or(1.) * 1.25).clamp(0.05, 16.))));
            let background = tool(cx, "background", "Switch Background", if self.dark { IconName::Sun } else { IconName::Moon }).on_click(
                cx.listener(|this, _, _, cx| {
                    this.dark = !this.dark;
                    cx.notify()
                }),
            );
            let zoom = self.zoom.map_or("Fit".to_owned(), |z| format!("{:.0}%", z * 100.));
            let status = div().text_sm().text_color(cx.theme().muted_foreground).child(zoom);
            header.render(Some(status.into_any_element()), tools, vec![background.into_any_element()], window, cx)
        });
        let picture = if let Some(image) = self.image.clone() {
            let size = image.size(0);
            div()
                .id("picture")
                .flex_1()
                .min_h_0()
                .overflow_scrollbar()
                .when(self.header.is_some(), |d| d.bg(if self.dark { black() } else { white() }))
                .child(img(image).object_fit(ObjectFit::Contain).map(|i| match self.zoom {
                    None => i.size_full(),
                    Some(z) => i.w(px(u32::from(size.width) as f32 * z)).h(px(u32::from(size.height) as f32 * z)).flex_shrink_0(),
                }))
                .test_text("Image Preview")
                .into_any_element()
        } else {
            let message = self.error.clone().unwrap_or_else(|| "Loading…".into());
            div().p_3().child(message.clone()).test_text(message).into_any_element()
        };
        v_flex().size_full().gap_2().children(header).child(picture)
    }
}
