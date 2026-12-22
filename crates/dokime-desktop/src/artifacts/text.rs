// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::tool;
use super::transfer::{follow, io};
use crate::{client, connection::host::Session};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    assets::IconName,
    base::{ElementExt, SelectableText, TestTextExt, TextSelection},
    component::{
        ActiveTheme, Selectable, Sizable, WindowExt,
        button::Button,
        h_flex,
        input::{Input, InputEvent, InputState},
        scroll::Scrollbar,
        v_flex,
    },
    *,
};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    ops::Range,
    sync::Arc,
};
use tempfile::NamedTempFile;

#[derive(Default)]
struct Index {
    len: u64,
    lines: usize,
}

impl Index {
    fn append(&mut self, bytes: &[u8], mut offsets: impl Write) -> std::io::Result<()> {
        if self.len == 0 && !bytes.is_empty() {
            offsets.write_all(&0u64.to_le_bytes())?;
            self.lines = 1;
        }
        for (i, &byte) in bytes.iter().enumerate() {
            if byte == b'\n' {
                if self.lines.is_multiple_of(BLOCK) {
                    offsets.write_all(&(self.len + i as u64 + 1).to_le_bytes())?;
                }
                self.lines += 1;
            }
        }
        self.len += bytes.len() as u64;
        Ok(())
    }
}

struct Cache {
    file: NamedTempFile,
    index: NamedTempFile,
}

impl Cache {
    fn reader(&self, line: usize) -> std::io::Result<BufReader<File>> {
        let mut index = self.index.reopen()?;
        index.seek(SeekFrom::Start((line / BLOCK) as u64 * 8))?;
        let mut start = [0; 8];
        index.read_exact(&mut start)?;
        let mut file = self.file.reopen()?;
        file.seek(SeekFrom::Start(u64::from_le_bytes(start)))?;
        let mut reader = BufReader::with_capacity(64 * 1024, file);
        for _ in 0..line % BLOCK {
            reader.skip_until(b'\n')?;
        }
        Ok(reader)
    }
    fn page(&self, range: Range<usize>) -> std::io::Result<Vec<String>> {
        let mut reader = self.reader(range.start)?;
        range
            .map(|_| {
                let mut bytes = vec![];
                let n = reader.by_ref().take(16384).read_until(b'\n', &mut bytes)?;
                if n == 16384 && bytes.last() != Some(&b'\n') {
                    reader.skip_until(b'\n')?;
                    bytes.extend_from_slice("…".as_bytes());
                }
                Ok(String::from_utf8_lossy(&bytes).trim_end_matches(['\n', '\r']).to_string())
            })
            .collect()
    }

    async fn matches(&self, needle: &str, case: bool, start: usize, lines: usize) -> std::io::Result<Vec<usize>> {
        let mut reader = self.reader(start)?;
        let mut counts = Vec::with_capacity((lines - start).div_ceil(BLOCK));
        let mut bytes = Vec::new();
        let mut total = 0;
        for i in start..lines {
            if i % 4096 == 0 {
                tokio::task::yield_now().await;
            }
            bytes.clear();
            reader.by_ref().take(16384).read_until(b'\n', &mut bytes)?;
            if bytes.len() == 16384 && bytes.last() != Some(&b'\n') {
                reader.skip_until(b'\n')?;
            }
            if !case {
                bytes.make_ascii_lowercase();
            }
            total += String::from_utf8_lossy(&bytes).matches(needle).count();
            if (i + 1) % BLOCK == 0 || i + 1 == lines {
                counts.push(total);
            }
        }
        Ok(counts)
    }
}

// Virtualize blocks so wrapped lines can grow without a layout entry per log line.
const BLOCK: usize = 32;
/// One log line's height in pixels: dense, since log lines are read rather than tapped.
const LINE: f32 = 17.;

#[derive(Default)]
struct Page {
    rows: Vec<String>,
    read: Option<Task<()>>,
    stale: bool,
}

pub(super) struct Viewer {
    cache: Option<Arc<Cache>>,
    count: usize,
    scroll: ListState,
    live: bool,
    wrap: bool,
    query: Entity<InputState>,
    case: bool,
    matches: Vec<usize>,
    revision: u64,
    pending: Option<bool>,
    hit: Option<usize>,
    error: Option<String>,
    pages: std::collections::HashMap<usize, Page>,
    search: Option<Task<()>>,
    _stream: Task<()>,
    _updates: Task<()>,
}

impl Viewer {
    pub(super) fn new(host: Session, file: &dokime_sdk::ArtifactMetadata, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let id = file.artifact_id.clone();
        let complete = file.state() == dokime_sdk::ArtifactState::Complete;
        let pretty = complete && file.size_bytes <= 1024 * 1024 && file.filename.to_ascii_lowercase().ends_with(".json");
        let (tx, mut rx) = tokio::sync::watch::channel(None);
        let stream = client::unary(
            cx,
            async move {
                let cache = Arc::new(Cache {
                    file: NamedTempFile::new().map_err(io)?,
                    index: NamedTempFile::new().map_err(io)?,
                });
                let mut file = cache.file.reopen().map_err(io)?;
                let mut offsets = std::io::BufWriter::new(cache.index.reopen().map_err(io)?);
                let mut index = Index::default();
                let mut append = |bytes: &[u8]| {
                    file.write_all(bytes).map_err(io)?;
                    index.append(bytes, &mut offsets).map_err(io)?;
                    offsets.flush().map_err(io)?;
                    tx.send_replace(Some((cache.clone(), index.lines)));
                    Ok(())
                };
                if pretty {
                    let mut source = vec![];
                    follow(&host, id, |bytes| {
                        source.extend_from_slice(bytes);
                        Ok(())
                    })
                    .await?;
                    let bytes =
                        serde_json::from_slice::<serde_json::Value>(&source).and_then(|v| serde_json::to_vec_pretty(&v)).unwrap_or(source);
                    append(&bytes)
                } else {
                    follow(&host, id, append).await
                }
            },
            |this, result, cx| {
                this.live = false;
                if let Err(e) = result {
                    this.error = Some(crate::client::reason(&e).to_owned());
                }
                cx.notify();
            },
        );
        let updates = cx.spawn(async move |weak, cx| {
            while rx.changed().await.is_ok() {
                let Some((cache, n)) = rx.borrow_and_update().clone() else { continue };
                if weak
                    .update(cx, |this, cx| {
                        this.cache = Some(cache);
                        this.append(n, cx);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let viewer = Self::init(stream, updates, window, cx);
        if complete {
            viewer.scroll.set_follow_mode(FollowMode::Normal);
        }
        viewer
    }

    fn init(stream: Task<()>, updates: Task<()>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
        let focus = query.read(cx).focus_handle(cx);
        window.on_next_frame(move |w, cx| w.focus(&focus, cx));
        cx.subscribe(&query, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => {
                this.reset_search(cx);
            }
            InputEvent::PressEnter { shift, .. } => this.find(*shift, cx),
            _ => {}
        })
        .detach();
        let scroll = ListState::new(0, ListAlignment::Top, px(80.));
        scroll.set_follow_mode(FollowMode::Tail);
        Self {
            cache: None,
            count: 0,
            scroll,
            live: true,
            wrap: true,
            query,
            case: false,
            matches: vec![],
            revision: 0,
            pending: None,
            hit: None,
            error: None,
            pages: Default::default(),
            search: None,
            _stream: stream,
            _updates: updates,
        }
    }

    fn append(&mut self, n: usize, cx: &mut Context<Self>) {
        self.revision += 1;
        let old = self.count.div_ceil(BLOCK);
        let new = n.div_ceil(BLOCK);
        if let Some(page) = self.pages.get_mut(&old.saturating_sub(1)) {
            page.stale = true;
        }
        if new > old {
            if self.scroll.is_following_tail() && (old == 0 || new.ilog2() != old.ilog2()) {
                self.scroll.reset_with_uniform_height(new, px(BLOCK as f32 * LINE));
            } else {
                self.scroll.splice(old..old, new - old);
            }
        }
        self.count = n;
        if self.scroll.is_following_tail() {
            self.scroll.scroll_to_end();
        }
        self.search_tail(cx);
    }

    fn reset_search(&mut self, cx: &mut Context<Self>) {
        self.search = None;
        self.pending = None;
        self.hit = None;
        self.matches.clear();
        self.search_tail(cx);
        cx.notify();
    }

    fn find(&mut self, back: bool, cx: &mut Context<Self>) {
        if self.query.read(cx).value().is_empty() {
            return;
        }
        self.scroll.set_follow_mode(FollowMode::Normal);
        if self.matches.is_empty() {
            self.pending = Some(back);
            self.search_tail(cx);
        } else {
            self.step(back);
        }
        cx.notify();
    }

    fn search_tail(&mut self, cx: &mut Context<Self>) {
        let Some(cache) = self.cache.clone() else { return };
        let mut needle = self.query.read(cx).value().to_string();
        if needle.is_empty() || self.search.is_some() {
            return;
        }
        let case = self.case;
        if !case {
            needle.make_ascii_lowercase();
        }
        let count = self.count;
        let revision = self.revision;
        // The last line may have grown since the previous scan.
        let block = self.matches.len().saturating_sub(1);
        self.search =
            Some(client::unary(cx, async move { cache.matches(&needle, case, block * BLOCK, count).await }, move |this, result, cx| {
                this.search = None;
                match result {
                    Ok(counts) => {
                        this.matches.truncate(block);
                        let offset = this.matches.last().copied().unwrap_or_default();
                        this.matches.extend(counts.into_iter().map(|n| offset + n));
                        if let Some(back) = this.pending.take() {
                            this.step(back);
                        }
                        if revision != this.revision {
                            this.search_tail(cx);
                        }
                    }
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            }));
    }

    fn step(&mut self, back: bool) {
        let Some(&total) = self.matches.last() else { return };
        if total == 0 {
            return;
        }
        let hit = if back { (self.hit.unwrap_or(0) + total - 1) % total } else { self.hit.map_or(0, |i| (i + 1) % total) };
        self.hit = Some(hit);
        let block = self.matches.partition_point(|&n| n <= hit);
        self.scroll.scroll_to(ListOffset { item_ix: block, offset_in_item: px(0.) });
    }

    fn block(&mut self, block: usize, cx: &mut Context<Self>) -> Div {
        let start = block * BLOCK;
        let end = (start + BLOCK).min(self.count);
        if self.pages.len() > 12 {
            self.pages.retain(|&i, _| i.abs_diff(block) <= 5);
        }
        let page = self.pages.entry(block).or_default();
        if page.read.is_none()
            && (page.stale || page.rows.is_empty())
            && let Some(cache) = self.cache.clone()
        {
            page.stale = false;
            page.read = Some(client::unary(cx, async move { cache.page(start..end) }, move |this, result, cx| {
                let Some(page) = this.pages.get_mut(&block) else { return };
                page.read = None;
                match result {
                    Ok(rows) => page.rows = rows,
                    Err(e) => {
                        this.error = Some(e.to_string());
                        page.rows = vec![String::new(); end - start];
                    }
                }
                this.scroll.remeasure_items(block..block + 1);
                if this.scroll.is_following_tail() {
                    this.scroll.scroll_to_end();
                }
                cx.notify()
            }));
        }
        let mut body = v_flex().w_full().font_family(cx.theme().mono_font_family.clone()).text_size(px(12.)).line_height(px(LINE));
        if page.rows.is_empty() {
            return body.h(px(LINE * (end - start) as f32)).px_3().child("Loading…");
        }
        let mut needle = self.query.read(cx).value().to_string();
        if !self.case {
            needle.make_ascii_lowercase();
        }
        let mut ordinal = if block == 0 { 0 } else { self.matches.get(block - 1).copied().unwrap_or_default() };
        let theme = cx.theme();
        for (index, text) in page.rows.iter().enumerate() {
            let line = start + index;
            let mut current = None;
            let mut highlights = vec![];
            if !needle.is_empty() {
                let folded;
                let haystack = if self.case {
                    text
                } else {
                    folded = text.to_ascii_lowercase();
                    &folded
                };
                for (pos, _) in haystack.match_indices(&needle) {
                    let range = pos..pos + needle.len();
                    let active = block < self.matches.len() && self.hit == Some(ordinal);
                    if active {
                        current = Some(range.clone());
                    }
                    highlights.push((
                        range,
                        HighlightStyle {
                            background_color: Some(if active { theme.primary } else { theme.ring.opacity(0.36) }),
                            color: active.then_some(theme.primary_foreground),
                            ..Default::default()
                        },
                    ));
                    ordinal += 1;
                }
            }
            let mut content = SelectableText::new(("text", line), text.clone()).document_order(line as u64).highlights(highlights);
            let mut row = h_flex().items_start().min_h(px(LINE)).w_full();
            let active = current.is_some();
            if let Some(range) = current {
                content = content.reveal_range(range);
                row = row.bg(theme.ring.opacity(0.13));
            }
            body = body.child(
                row.child(
                    div()
                        .w(px(64.))
                        .pr_3()
                        .flex_shrink_0()
                        .text_right()
                        .text_color(theme.muted_foreground)
                        .child((line + 1).to_string())
                        .test_text(if active { format!("Line {}", line + 1) } else { (line + 1).to_string() }),
                )
                .child(
                    div()
                        .id(("line", line))
                        .flex_1()
                        .min_w_0()
                        .when(!self.wrap, |d| d.whitespace_nowrap().overflow_x_scroll())
                        .child(content)
                        .test_support()
                        .test_text(text.clone()),
                ),
            );
        }
        body
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        let theme = cx.theme();
        let follow = self.scroll.is_following_tail();
        let status = if let Some(e) = &self.error {
            e.clone()
        } else if self.count == 0 && self.live {
            "Reading…".into()
        } else {
            format!(
                "{}{} Lines",
                if self.live && follow {
                    "Live · "
                } else if self.live {
                    "Paused · "
                } else {
                    ""
                },
                self.count
            )
        };
        let count = if self.search.is_some() {
            "Finding…".into()
        } else if let Some(n) = self.matches.last() {
            format!("{} / {n}", self.hit.map_or(0, |i| i + 1))
        } else {
            String::new()
        };
        let narrow = window.viewport_size().width < px(640.);
        v_flex()
            .id("viewer")
            .size_full()
            .overflow_hidden()
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                if e.keystroke.modifiers.control && e.keystroke.key == "f" {
                    w.focus(&this.query.read(cx).focus_handle(cx), cx);
                    cx.stop_propagation();
                } else if e.keystroke.key == "escape" {
                    w.close_dialog(cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                h_flex()
                    .keep_text_selection("toolbar")
                    .flex_shrink_0()
                    .gap_1()
                    .pb_2()
                    .when(narrow, |d| d.flex_wrap())
                    .child(
                        div()
                            .w(rems(20.))
                            .min_w(px(100.))
                            .flex_shrink(1.)
                            .child(Input::new(&self.query).id("find-text").small().min_h(crate::settings_page::control_height(cx))),
                    )
                    .child(div().text_sm().text_color(theme.muted_foreground).child(count.clone()).test_text(count))
                    .child(
                        tool(cx, "previous", "Previous Match (Shift+Enter)", IconName::ChevronUp)
                            .on_click(cx.listener(|this, _, _, cx| this.find(true, cx))),
                    )
                    .child(
                        tool(cx, "find", "Next Match (Enter)", IconName::ChevronDown)
                            .on_click(cx.listener(|this, _, _, cx| this.find(false, cx))),
                    )
                    .child(tool(cx, "case", "Match Case", IconName::CaseSensitive).selected(self.case).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.case = !this.case;
                            this.reset_search(cx)
                        },
                    )))
                    .child(div().flex_1())
                    .child(
                        Button::new("follow")
                            .h(crate::settings_page::control_height(cx))
                            .icon(if follow { IconName::Check } else { IconName::ArrowDown })
                            .label("Follow")
                            .selected(follow)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.scroll.set_follow_mode(if this.scroll.is_following_tail() {
                                    FollowMode::Normal
                                } else {
                                    FollowMode::Tail
                                });
                                cx.notify()
                            })),
                    )
                    .child(tool(cx, "wrap", "Wrap Lines", IconName::TextWrap).selected(self.wrap).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.wrap = !this.wrap;
                            this.scroll.remeasure();
                            cx.notify()
                        },
                    )))
                    .child(tool(cx, "copy", "Copy", IconName::Copy).on_click(cx.listener(|this, _, w, cx| {
                        let mut text = TextSelection::selected_text(w, cx);
                        if text.is_empty() {
                            let mut blocks = this
                                .pages
                                .keys()
                                .copied()
                                .filter(|&i| {
                                    !this.scroll.item_is_above_viewport(i).unwrap_or(true)
                                        && !this.scroll.item_is_below_viewport(i).unwrap_or(true)
                                })
                                .collect::<Vec<_>>();
                            blocks.sort_unstable();
                            text = blocks.iter().flat_map(|i| this.pages[i].rows.iter().map(String::as_str)).collect::<Vec<_>>().join("\n");
                        }
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }))),
            )
            .child(
                div()
                    .pb_2()
                    .text_xs()
                    .text_color(if self.error.is_some() { theme.danger } else { theme.muted_foreground })
                    .child(status.clone())
                    .test_text(status),
            )
            .child(
                div()
                    .id("log")
                    .flex_1()
                    .relative()
                    .overflow_hidden()
                    .child(
                        list(self.scroll.clone(), move |block, _, cx| {
                            weak.update(cx, |this, cx| this.block(block, cx).into_any_element())
                                .unwrap_or_else(|_| div().into_any_element())
                        })
                        .size_full(),
                    )
                    .child(Scrollbar::vertical(&self.scroll))
                    .py_1()
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .rounded(theme.radius)
                    .test_support(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, Cache, Index, NamedTempFile, Seek, SeekFrom, Task, TextSelection, Viewer, Write};
    use crate::testing::{act, open};
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{ScrollDelta, TestAppContext, point, px};

    #[gpui_kit::test]
    fn live_text_and_search(cx: &mut TestAppContext) {
        let mut cache = Cache {
            file: NamedTempFile::new().unwrap(),
            index: NamedTempFile::new().unwrap(),
        };
        let mut index = Index::default();
        let bytes = format!("begin match\n{}end match match", "reading\n".repeat(2048));
        cache.file.write_all(bytes.as_bytes()).unwrap();
        index.append(bytes.as_bytes(), &mut cache.index).unwrap();
        let cache = Arc::new(cache);
        let (window, viewer) = open(cx, |w, cx| Viewer::init(Task::ready(()), Task::ready(()), w, cx));
        let wait = |cx: &mut TestAppContext, text: &str| {
            for _ in 0..500 {
                let mut found = false;
                act(window, cx, |w, _| found = super::super::tests::shown(w, text));
                if found {
                    return;
                }
                std::thread::yield_now();
            }
            panic!("missing {text}")
        };
        wait(cx, "Reading…");
        viewer.update(cx, |v, cx| {
            v.cache = Some(cache.clone());
            v.append(index.lines, cx);
            cx.notify()
        });
        wait(cx, "end match match");
        wait(cx, "Live · 2050 Lines");
        act(window, cx, |w, cx| w.scroll("log", ScrollDelta::Pixels(point(px(0.), px(400.))), cx));
        wait(cx, "Paused · 2050 Lines");
        act(window, cx, |w, cx| {
            w.click("find-text", cx);
            w.input("match", cx);
            w.press("enter", cx);
        });
        wait(cx, "1 / 3");
        wait(cx, "begin match");
        act(window, cx, |w, cx| w.press("shift-enter", cx));
        wait(cx, "3 / 3");
        wait(cx, "end match match");
        act(window, cx, |w, cx| w.click("previous", cx));
        wait(cx, "2 / 3");
        act(window, cx, |w, cx| w.click("follow", cx));
        let mut file = cache.file.reopen().unwrap();
        let mut offsets = cache.index.reopen().unwrap();
        file.seek(SeekFrom::End(0)).unwrap();
        offsets.seek(SeekFrom::End(0)).unwrap();
        file.write_all(b"\nappended").unwrap();
        index.append(b"\nappended", offsets).unwrap();
        viewer.update(cx, |v, cx| {
            v.append(index.lines, cx);
            cx.notify()
        });
        wait(cx, "appended");
        act(window, cx, |w, cx| {
            w.click("wrap", cx);
            let bounds = w.find(("line", 2050usize)).bounds();
            let start = point(bounds.left() + px(1.), bounds.center().y);
            w.drag(start, start + point(px(130.), px(0.)), cx);
            assert_eq!(TextSelection::selected_text(w, cx), "appended");
            w.click("copy", cx);
            assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "appended");
        });
    }

    #[tokio::test]
    async fn pages_and_search_cross_chunk_boundaries() -> std::io::Result<()> {
        let mut cache = Cache {
            file: NamedTempFile::new()?,
            index: NamedTempFile::new()?,
        };
        let mut index = Index::default();
        for bytes in [b"one\r".as_slice(), b"\ntw", b"o\nthree"] {
            cache.file.write_all(bytes)?;
            index.append(bytes, &mut cache.index)?;
        }
        assert_eq!(cache.page(1..3)?, ["two", "three"]);
        assert_eq!(cache.matches("two", true, 0, index.lines).await?, [1]);
        Ok(())
    }
}
