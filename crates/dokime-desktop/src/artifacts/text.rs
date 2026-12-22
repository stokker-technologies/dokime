// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::transfer::{follow, io};
use super::{Header, tool};
use crate::{
    client,
    components::{code, code_line},
    connection::host::Session,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    assets::IconName,
    base::{ElementExt, SelectableText, TestTextExt, TextSelection},
    component::{
        ActiveTheme, Icon, Rope, Selectable, Sizable, WindowExt,
        button::Button,
        h_flex,
        highlighter::{HighlightTheme, SyntaxHighlighter},
        input::{Input, InputEvent, InputGroup, InputGroupAddon, InputGroupAddonAlignment, InputState},
        scroll::Scrollbar,
        v_flex,
    },
    *,
};
use regex::{Regex, RegexBuilder};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    ops::Range,
    sync::{Arc, OnceLock},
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
    /// The parsed file, once it is complete and its format is known.
    syntax: OnceLock<SyntaxHighlighter>,
}

type Styles = Vec<(Range<usize>, HighlightStyle)>;

struct Row {
    text: String,
    styles: Styles,
}

/// Reads one line without its ending into `bytes`, cutting a very long one short, and returns
/// how far the reader moved. Pages and searches share it, so both see the same text.
fn read_row(reader: &mut impl BufRead, bytes: &mut Vec<u8>) -> std::io::Result<usize> {
    bytes.clear();
    let mut read = reader.by_ref().take(LONGEST as u64).read_until(b'\n', bytes)?;
    let cut = read == LONGEST && bytes.last() != Some(&b'\n');
    if cut {
        read += reader.skip_until(b'\n')?;
    }
    while matches!(bytes.last(), Some(b'\n' | b'\r')) {
        bytes.pop();
    }
    if cut {
        bytes.extend_from_slice("…".as_bytes());
    }
    Ok(read)
}

/// Where `pattern` matches in a line. An empty match has nothing to show, so it does not count.
fn hits<'a>(pattern: &'a Regex, text: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
    pattern.find_iter(text).map(|m| m.range()).filter(|range| !range.is_empty())
}

/// Lays search matches over syntax colours. Text runs cannot overlap, so a match replaces the
/// colours under it. Both inputs are in order.
fn overlay(syntax: &Styles, matches: Styles) -> Styles {
    if matches.is_empty() {
        return syntax.clone();
    }
    let mut runs = Vec::with_capacity(syntax.len() + matches.len());
    let mut hits = matches.iter().map(|(range, _)| range).peekable();
    for (range, style) in syntax {
        let mut start = range.start;
        while let Some(hit) = hits.peek()
            && hit.start < range.end
        {
            if start < hit.start {
                runs.push((start..hit.start, *style));
            }
            start = start.max(hit.end);
            if hit.end > range.end {
                break;
            }
            hits.next();
        }
        if start < range.end {
            runs.push((start..range.end, *style));
        }
    }
    runs.extend(matches);
    runs.sort_unstable_by_key(|(range, _)| range.start);
    runs
}

/// The highlighter's name for a file's format.
fn language(filename: &str) -> Option<&'static str> {
    Some(match filename.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "json" | "jsonc" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "html" | "htm" | "xml" | "xsd" | "xsl" | "svg" => "html",
        _ => return None,
    })
}

impl Cache {
    fn new() -> std::io::Result<Self> {
        Ok(Self {
            file: NamedTempFile::new()?,
            index: NamedTempFile::new()?,
            syntax: OnceLock::new(),
        })
    }

    /// Parses the whole file for its colours. Large files and other encodings stay plain.
    fn parse(&self, language: &str) -> std::io::Result<()> {
        let mut file = self.file.reopen()?;
        if file.metadata()?.len() > PARSED {
            return Ok(());
        }
        let mut bytes = vec![];
        file.read_to_end(&mut bytes)?;
        if let Ok(text) = String::from_utf8(bytes) {
            let mut syntax = SyntaxHighlighter::new(language);
            syntax.update(None, &Rope::from(text), None);
            let _ = self.syntax.set(syntax);
        }
        Ok(())
    }

    /// A reader at the start of `line`, and that line's offset in the file.
    fn reader(&self, line: usize) -> std::io::Result<(BufReader<File>, usize)> {
        let mut index = self.index.reopen()?;
        index.seek(SeekFrom::Start((line / BLOCK) as u64 * 8))?;
        let mut start = [0; 8];
        index.read_exact(&mut start)?;
        let mut file = self.file.reopen()?;
        let mut offset = file.seek(SeekFrom::Start(u64::from_le_bytes(start)))? as usize;
        let mut reader = BufReader::with_capacity(64 * 1024, file);
        for _ in 0..line % BLOCK {
            offset += reader.skip_until(b'\n')?;
        }
        Ok((reader, offset))
    }

    fn page(&self, range: Range<usize>, theme: &HighlightTheme) -> std::io::Result<Vec<Row>> {
        let (mut reader, mut offset) = self.reader(range.start)?;
        let mut bytes = vec![];
        range
            .map(|_| {
                let read = read_row(&mut reader, &mut bytes)?;
                let text = String::from_utf8_lossy(&bytes).into_owned();
                let end = offset + text.len().min(read);
                let styles = self.syntax.get().map_or_else(Vec::new, |syntax| {
                    let runs = syntax.styles(&(offset..end), theme).into_iter();
                    runs.map(|(run, style)| (run.start.max(offset) - offset..run.end.min(end).saturating_sub(offset), style))
                        .filter(|(run, style)| style.color.is_some() && !run.is_empty() && text.get(run.clone()).is_some())
                        .collect()
                });
                offset += read;
                Ok(Row { text, styles })
            })
            .collect()
    }

    async fn matches(&self, pattern: &Regex, start: usize, lines: usize) -> std::io::Result<Vec<usize>> {
        let (mut reader, _) = self.reader(start)?;
        let mut counts = Vec::with_capacity((lines - start).div_ceil(BLOCK));
        let mut bytes = Vec::new();
        let mut total = 0;
        for i in start..lines {
            if i % 1024 == 0 {
                tokio::task::yield_now().await;
            }
            read_row(&mut reader, &mut bytes)?;
            total += hits(pattern, &String::from_utf8_lossy(&bytes)).count();
            if (i + 1) % BLOCK == 0 || i + 1 == lines {
                counts.push(total);
            }
        }
        Ok(counts)
    }
}

// Virtualize blocks so wrapped lines can grow without a layout entry per log line.
const BLOCK: usize = 32;
/// The most bytes of one line that are shown and searched.
const LONGEST: usize = 16 * 1024;
/// The largest file, in bytes, that is parsed for syntax colours.
const PARSED: u64 = 8 * 1024 * 1024;
/// How large a search pattern may compile to, so typing one never stalls the window.
const PATTERN: usize = 1024 * 1024;

#[derive(Default)]
struct Page {
    rows: Vec<Row>,
    read: Option<Task<()>>,
    stale: bool,
}

pub(super) struct Viewer {
    header: Header,
    cache: Option<Arc<Cache>>,
    count: usize,
    scroll: ListState,
    /// The host is still sending the file.
    reading: bool,
    /// The file is still being written.
    live: bool,
    wrap: bool,
    query: Entity<InputState>,
    case: bool,
    regex: bool,
    /// What the query searches for: nothing yet, a pattern, or why it is not one.
    pattern: Option<Result<Regex, SharedString>>,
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
    pub(super) fn new(
        host: Session, file: &dokime_sdk::ArtifactMetadata, header: Header, window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let id = file.artifact_id.clone();
        let complete = file.state() == dokime_sdk::ArtifactState::Complete;
        let language = language(&file.filename);
        let pretty = complete && file.size_bytes <= 1024 * 1024 && language == Some("json");
        let (tx, mut rx) = tokio::sync::watch::channel(None);
        let stream = client::unary(
            cx,
            async move {
                let cache = Arc::new(Cache::new().map_err(io)?);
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
                    append(&bytes)?;
                } else {
                    follow(&host, id, append).await?;
                }
                if let Some(language) = language {
                    cache.parse(language).map_err(io)?;
                }
                Ok::<_, tonic::Status>(())
            },
            |this, result, cx| {
                this.reading = false;
                this.live = false;
                this.reload();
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
        let mut viewer = Self::init(header, stream, updates, window, cx);
        if complete {
            viewer.live = false;
            // A list that followed its tail stays anchored there; a finished file opens at its start.
            viewer.scroll = ListState::new(0, ListAlignment::Top, px(80.));
        }
        viewer
    }

    fn init(header: Header, stream: Task<()>, updates: Task<()>, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
        // The colours and the line height both follow the theme.
        cx.observe_global::<component::Theme>(|this, cx| {
            this.reload();
            this.scroll.remeasure();
            cx.notify();
        })
        .detach();
        let scroll = ListState::new(0, ListAlignment::Top, px(80.));
        scroll.set_follow_mode(FollowMode::Tail);
        Self {
            header,
            cache: None,
            count: 0,
            scroll,
            reading: true,
            live: true,
            wrap: true,
            query,
            case: false,
            regex: false,
            pattern: None,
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

    /// Reads the shown pages again, keeping their rows on screen until the new ones arrive.
    fn reload(&mut self) {
        for page in self.pages.values_mut() {
            page.stale = true;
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
                self.scroll.reset_with_uniform_height(new, code_line(cx) * BLOCK as f32);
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
        let query = self.query.read(cx).value().to_string();
        self.pattern = (!query.is_empty()).then(|| {
            RegexBuilder::new(&if self.regex { query } else { regex::escape(&query) })
                .case_insensitive(!self.case)
                .size_limit(PATTERN)
                .build()
                .map_err(|error| {
                    // The last line has the reason; those above it draw the pattern in fixed-width text.
                    let text = error.to_string();
                    let reason = text.lines().last().unwrap_or_default();
                    SharedString::from(reason.trim_start_matches("error: ").to_owned())
                })
        });
        self.search_tail(cx);
        cx.notify();
    }

    fn find(&mut self, back: bool, cx: &mut Context<Self>) {
        if !matches!(self.pattern, Some(Ok(_))) {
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
        let Some(Ok(pattern)) = self.pattern.clone() else { return };
        if self.search.is_some() {
            return;
        }
        let count = self.count;
        let revision = self.revision;
        // The last line may have grown since the previous scan.
        let block = self.matches.len().saturating_sub(1);
        self.search =
            Some(client::unary(cx, async move { cache.matches(&pattern, block * BLOCK, count).await }, move |this, result, cx| {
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
            let theme = cx.theme().highlight_theme.clone();
            page.read = Some(client::unary(cx, async move { cache.page(start..end, &theme) }, move |this, result, cx| {
                let Some(page) = this.pages.get_mut(&block) else { return };
                page.read = None;
                match result {
                    Ok(rows) => page.rows = rows,
                    Err(e) => {
                        this.error = Some(e.to_string());
                        page.rows = (start..end).map(|_| Row { text: String::new(), styles: vec![] }).collect();
                    }
                }
                this.scroll.remeasure_items(block..block + 1);
                if this.scroll.is_following_tail() {
                    this.scroll.scroll_to_end();
                }
                cx.notify()
            }));
        }
        let mut body = code(cx).flex().flex_col().w_full();
        let line_height = code_line(cx);
        if page.rows.is_empty() {
            return body.h(line_height * (end - start) as f32).px_3().child("Loading…");
        }
        let pattern = self.pattern.as_ref().and_then(|p| p.as_ref().ok());
        let mut ordinal = if block == 0 { 0 } else { self.matches.get(block - 1).copied().unwrap_or_default() };
        let theme = cx.theme();
        for (index, Row { text, styles }) in page.rows.iter().enumerate() {
            let line = start + index;
            let mut current = None;
            let mut matches = vec![];
            for range in pattern.into_iter().flat_map(|pattern| hits(pattern, text)) {
                let active = block < self.matches.len() && self.hit == Some(ordinal);
                if active {
                    current = Some(range.clone());
                }
                matches.push((
                    range,
                    HighlightStyle {
                        background_color: Some(if active { theme.primary } else { theme.ring.opacity(0.36) }),
                        color: active.then_some(theme.primary_foreground),
                        ..Default::default()
                    },
                ));
                ordinal += 1;
            }
            let mut content =
                SelectableText::new(("text", line), text.clone()).document_order(line as u64).highlights(overlay(styles, matches));
            let mut row = h_flex().items_start().min_h(line_height).w_full().pr_4();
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

impl Viewer {
    fn status(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let (status, color) = if let Some(error) = &self.error {
            (error.clone(), theme.danger)
        } else if self.count == 0 && self.reading {
            ("Reading…".to_owned(), theme.muted_foreground)
        } else {
            let state = match (self.live, self.scroll.is_following_tail()) {
                (true, true) => "Live · ",
                (true, false) => "Paused · ",
                (false, _) => "",
            };
            (format!("{state}{} {}", self.count, if self.count == 1 { "Line" } else { "Lines" }), theme.muted_foreground)
        };
        div().text_sm().text_color(color).child(status.clone()).test_text(status).into_any_element()
    }

    /// The Find field with everything that shapes the search inside it, and the match buttons.
    fn search(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let height = crate::settings_page::control_height(cx);
        let invalid = match &self.pattern {
            Some(Err(reason)) => Some(reason.clone()),
            _ => None,
        };
        // A live file is searched again as it grows; the count stays up meanwhile.
        let count = match (&self.pattern, self.matches.last()) {
            (None, _) => String::new(),
            (Some(Err(_)), _) => "Invalid Pattern".into(),
            (_, Some(0)) => "No Matches".into(),
            (_, Some(n)) => format!("{} / {n}", self.hit.map_or(0, |i| i + 1)),
            (_, None) if self.search.is_some() => "Finding…".into(),
            _ => String::new(),
        };
        let toggle = |id, label, icon, on| tool(cx, id, label, icon).size(height - px(6.)).selected(on);
        let result = div()
            .id("find-result")
            .text_xs()
            .whitespace_nowrap()
            .text_color(if invalid.is_some() { theme.danger } else { theme.muted_foreground })
            .when_some(invalid.clone(), |d, reason| d.tooltip(move |w, cx| component::tooltip::Tooltip::new(reason.clone()).build(w, cx)))
            .child(count.clone())
            .test_text(count);
        let options = InputGroupAddon::new("find-options")
            .align(InputGroupAddonAlignment::InlineEnd)
            .gap_0p5()
            .child(result)
            .child(
                toggle("case", "Match Case (Alt+C)", IconName::CaseSensitive, self.case)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_case(cx))),
            )
            .child(
                toggle("regex", "Regular Expression (Alt+R)", IconName::Regex, self.regex)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_regex(cx))),
            );
        let field = InputGroup::new("find-field")
            .small()
            .h(height)
            .invalid(invalid.is_some())
            .addon(InputGroupAddon::new("find-icon").child(Icon::new(IconName::Search).small()))
            .input(Input::new(&self.query).id("find-text"))
            .addon(options);
        h_flex()
            .w_full()
            .gap_1()
            .child(div().flex_1().min_w_0().child(field))
            .child(
                tool(cx, "previous", "Previous Match (Shift+Enter)", IconName::ChevronUp)
                    .on_click(cx.listener(|this, _, _, cx| this.find(true, cx))),
            )
            .child(
                tool(cx, "find", "Next Match (Enter)", IconName::ChevronDown).on_click(cx.listener(|this, _, _, cx| this.find(false, cx))),
            )
    }

    fn toggle_case(&mut self, cx: &mut Context<Self>) {
        self.case = !self.case;
        self.reset_search(cx);
    }

    fn toggle_regex(&mut self, cx: &mut Context<Self>) {
        self.regex = !self.regex;
        self.reset_search(cx);
    }

    fn actions(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let following = self.scroll.is_following_tail();
        let follow = self.live.then(|| {
            Button::new("follow")
                .h(crate::settings_page::control_height(cx))
                .icon(if following { IconName::Check } else { IconName::ArrowDown })
                .label("Follow")
                .selected(following)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.scroll.set_follow_mode(if this.scroll.is_following_tail() { FollowMode::Normal } else { FollowMode::Tail });
                    cx.notify()
                }))
                .into_any_element()
        });
        let wrap = tool(cx, "wrap", "Wrap Lines", IconName::TextWrap).selected(self.wrap).on_click(cx.listener(|this, _, _, cx| {
            this.wrap = !this.wrap;
            this.scroll.remeasure();
            cx.notify()
        }));
        let copy = tool(cx, "copy", "Copy", IconName::Copy).on_click(cx.listener(|this, _, w, cx| this.copy(w, cx)));
        follow.into_iter().chain([wrap.into_any_element(), copy.into_any_element()]).collect()
    }

    /// Copies the selection, or the lines on screen when nothing is selected.
    fn copy(&self, window: &mut Window, cx: &mut Context<Self>) {
        let mut text = TextSelection::selected_text(window, cx);
        if text.is_empty() {
            let shown = |i: &usize| {
                !self.scroll.item_is_above_viewport(*i).unwrap_or(true) && !self.scroll.item_is_below_viewport(*i).unwrap_or(true)
            };
            let mut blocks = self.pages.keys().copied().filter(shown).collect::<Vec<_>>();
            blocks.sort_unstable();
            text = blocks.iter().flat_map(|i| self.pages[i].rows.iter().map(|row| row.text.as_str())).collect::<Vec<_>>().join("\n");
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        let header = self.header.render(Some(self.status(cx)), self.search(cx), self.actions(cx), window, cx);
        let theme = cx.theme();
        v_flex()
            .id("viewer")
            .size_full()
            .gap_2()
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                let keys = e.keystroke.modifiers;
                match e.keystroke.key.as_str() {
                    "f" if keys.control => w.focus(&this.query.read(cx).focus_handle(cx), cx),
                    "c" if keys.alt && !keys.control => this.toggle_case(cx),
                    "r" if keys.alt && !keys.control => this.toggle_regex(cx),
                    "escape" => w.close_dialog(cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(header.keep_text_selection("toolbar"))
            .child(
                div()
                    .id("log")
                    .flex_1()
                    .min_h_0()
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
    use super::{Arc, Cache, HighlightStyle, HighlightTheme, Index, Regex, Seek, SeekFrom, Task, TextSelection, Viewer, Write, overlay};
    use crate::artifacts::Header;
    use crate::testing::{act, open};
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{ScrollDelta, TestAppContext, component::ActiveTheme, point, px, size};

    #[gpui_kit::test]
    fn live_text_and_search(cx: &mut TestAppContext) {
        let mut cache = Cache::new().unwrap();
        let mut index = Index::default();
        let bytes = format!("begin match\n{}end match match", "reading\n".repeat(2048));
        cache.file.write_all(bytes.as_bytes()).unwrap();
        index.append(bytes.as_bytes(), &mut cache.index).unwrap();
        let cache = Arc::new(cache);
        let (window, viewer) = open(cx, |w, cx| Viewer::init(Header::new("logs/a.log", |_| {}), Task::ready(()), Task::ready(()), w, cx));
        cx.simulate_window_resize(window.into(), size(px(1300.), px(900.)));
        cx.update(|cx| assert!(cx.theme().highlight_theme.style("property").is_some_and(|style| style.color == Some(cx.theme().ring))));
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
        // One row: the name, the search in the middle, the actions.
        act(window, cx, |w, _| {
            let [name, find, close] = ["file-name", "find-text", "close-view"].map(|id| w.find(id).bounds());
            assert!(name.right() < find.left() && find.right() < close.left());
            assert!((find.center().y - close.center().y).abs() < px(2.));
        });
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
        // The same field takes a regular expression, and says when it is not one.
        act(window, cx, |w, cx| {
            w.click("regex", cx);
            w.click("find-text", cx);
            w.press("ctrl-a", cx);
            w.input("^(begin|end", cx);
        });
        wait(cx, "Invalid Pattern");
        act(window, cx, |w, cx| w.input(")", cx));
        wait(cx, "0 / 2");
        act(window, cx, |w, cx| {
            w.press("ctrl-a", cx);
            w.input("END", cx);
        });
        wait(cx, "0 / 1");
        act(window, cx, |w, cx| w.press("alt-c", cx));
        wait(cx, "No Matches");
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
        let mut cache = Cache::new()?;
        let mut index = Index::default();
        for bytes in [b"one\r".as_slice(), b"\ntw", b"o\nthree"] {
            cache.file.write_all(bytes)?;
            index.append(bytes, &mut cache.index)?;
        }
        let rows = cache.page(1..3, &HighlightTheme::default_light())?;
        assert_eq!(rows.iter().map(|row| row.text.as_str()).collect::<Vec<_>>(), ["two", "three"]);
        assert_eq!(cache.matches(&Regex::new("^t.*[oe]$").unwrap(), 0, index.lines).await?, [2]);
        Ok(())
    }

    #[test]
    fn known_formats_are_coloured_under_matches() -> std::io::Result<()> {
        for (name, source, token) in [
            ("a.json", "{\n  \"mode\": \"fast\"\n}", "\"fast\""),
            ("a.TOML", "[run]\n  mode = \"fast\"", "\"fast\""),
            ("a.yml", "run:\n  mode: \"fast\"", "\"fast\""),
            ("a.xml", "<run>\n  <mode>fast</mode>\n</run>", "mode"),
        ] {
            let mut cache = Cache::new()?;
            cache.file.write_all(source.as_bytes())?;
            Index::default().append(source.as_bytes(), &mut cache.index)?;
            cache.parse(super::language(name).unwrap())?;
            // The second line, so its colours must be placed by its offset in the file.
            let row = cache.page(1..2, &HighlightTheme::default_light())?.remove(0);
            assert!(row.styles.iter().any(|(range, _)| &row.text[range.clone()] == token), "{name}: {:?}", row.styles);
        }
        let style = HighlightStyle::default();
        let runs = overlay(&vec![(0..4, style), (6..9, style)], vec![(2..7, style)]);
        assert_eq!(runs.into_iter().map(|(range, _)| range).collect::<Vec<_>>(), [0..2, 2..7, 7..9]);
        assert!(super::language("device.log").is_none());
        Ok(())
    }
}
