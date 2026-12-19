// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::transfer::{follow, io};
use crate::{client, connection::host::Session};
use gpui_kit::{
    base::TestTextExt,
    component::{
        button::Button,
        h_flex,
        input::{Input, InputState},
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
                offsets.write_all(&(self.len + i as u64 + 1).to_le_bytes())?;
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
        index.seek(SeekFrom::Start(line as u64 * 8))?;
        let mut start = [0; 8];
        index.read_exact(&mut start)?;
        let mut file = self.file.reopen()?;
        file.seek(SeekFrom::Start(u64::from_le_bytes(start)))?;
        Ok(BufReader::new(file))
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
    fn find(&self, needle: &str, start: usize, end: usize) -> std::io::Result<Option<usize>> {
        if start >= end || needle.is_empty() {
            return Ok(None);
        }
        let mut reader = self.reader(start)?;
        let mut line = start;
        let mut tail = vec![];
        loop {
            let data = reader.fill_buf()?;
            if data.is_empty() {
                return Ok(None);
            }
            let n = data.len();
            tail.extend_from_slice(data);
            if let Some(i) = tail.windows(needle.len()).position(|s| s == needle.as_bytes()) {
                line += tail[..i].iter().filter(|&&b| b == b'\n').count();
                return Ok((line < end).then_some(line));
            }
            let consumed = tail.len().saturating_sub(needle.len() - 1);
            line += tail.drain(..consumed).filter(|&b| b == b'\n').count();
            if line >= end {
                return Ok(None);
            }
            reader.consume(n);
        }
    }
}

pub(super) struct Viewer {
    cache: Option<Arc<Cache>>,
    count: usize,
    scroll: UniformListScrollHandle,
    follow: bool,
    query: Entity<InputState>,
    hit: Option<usize>,
    status: String,
    page: Range<usize>,
    rows: Vec<String>,
    read: Option<Task<()>>,
    search: Option<Task<()>>,
    _stream: Task<()>,
    _updates: Task<()>,
}

impl Viewer {
    pub(super) fn new(host: Session, id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
                follow(&host, id, |bytes| {
                    file.write_all(bytes).map_err(io)?;
                    index.append(bytes, &mut offsets).map_err(io)?;
                    offsets.flush().map_err(io)?;
                    tx.send_replace(Some((cache.clone(), index.lines)));
                    Ok(())
                })
                .await
            },
            |this, result, cx| {
                this.status = result.err().map(|e| e.message().to_owned()).unwrap_or_default();
                cx.notify();
            },
        );
        let updates = cx.spawn(async move |weak, cx| {
            while rx.changed().await.is_ok() {
                let Some((cache, n)) = rx.borrow_and_update().clone() else { continue };
                if weak
                    .update(cx, |this, cx| {
                        this.cache = Some(cache);
                        if this.page.end >= this.count {
                            this.page = 0..0;
                            this.read = None;
                        }
                        this.count = n;
                        if this.follow {
                            this.scroll.scroll_to_bottom();
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            cache: None,
            count: 0,
            scroll: UniformListScrollHandle::default(),
            follow: true,
            query: cx.new(|cx| InputState::new(window, cx).placeholder("Find")),
            hit: None,
            status: "Reading…".into(),
            page: 0..0,
            rows: vec![],
            read: None,
            search: None,
            _stream: stream,
            _updates: updates,
        }
    }

    fn find(&mut self, cx: &mut Context<Self>) {
        let Some(cache) = self.cache.clone() else { return };
        let needle = self.query.read(cx).value().to_string();
        let start = self.hit.map_or(0, |i| i + 1);
        let count = self.count;
        self.follow = false;
        self.search = Some(client::unary(
            cx,
            async move {
                match cache.find(&needle, start, count)? {
                    Some(i) => Ok(Some(i)),
                    None => cache.find(&needle, 0, start),
                }
            },
            |this, result, cx| {
                this.hit = result.ok().flatten();
                if let Some(i) = this.hit {
                    this.scroll.scroll_to_item(i, ScrollStrategy::Center);
                    this.status = format!("Line {}", i + 1);
                } else {
                    this.status = "No Match".into();
                }
                cx.notify();
            },
        ));
    }

    fn lines(&mut self, visible: Range<usize>, cx: &mut Context<Self>) -> Vec<Div> {
        if (visible.start < self.page.start || visible.end > self.page.end)
            && let Some(cache) = self.cache.clone()
        {
            let range = visible.start.saturating_sub(48)..(visible.end + 48).min(self.count);
            self.page = range.clone();
            self.rows.clear();
            self.read = Some(client::unary(cx, async move { cache.page(range) }, |this, result, cx| {
                match result {
                    Ok(rows) => this.rows = rows,
                    Err(e) => this.status = e.to_string(),
                }
                cx.notify();
            }));
        }
        visible
            .map(|i| {
                h_flex().h(px(22.)).gap_2().font_family("Roboto Mono").child(format!("{}", i + 1)).child({
                    let text = self.rows.get(i.saturating_sub(self.page.start)).cloned().unwrap_or_default();
                    div().truncate().child(text.clone()).test_text(text)
                })
            })
            .collect()
    }
}
impl Render for Viewer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        v_flex()
            .gap_2()
            .h(px(420.))
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.query).id("find-text")))
                    .child(Button::new("find").label("Find Next").on_click(cx.listener(|this, _, _, cx| this.find(cx))))
                    .child(Button::new("follow").label(if self.follow { "Pause" } else { "Follow" }).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.follow = !this.follow;
                            if this.follow {
                                this.scroll.scroll_to_bottom();
                            }
                            cx.notify();
                        },
                    ))),
            )
            .child(self.status.clone().test_text(self.status.clone()))
            .child(
                uniform_list("lines", self.count, move |range, _, cx| {
                    weak.update(cx, |this, cx| this.lines(range, cx)).unwrap_or_default()
                })
                .track_scroll(&self.scroll)
                .flex_1(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Cache, Index, NamedTempFile, Write};
    #[test]
    fn pages_and_search_cross_chunk_boundaries() -> std::io::Result<()> {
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
        assert_eq!(cache.find("two", 0, index.lines)?, Some(1));
        assert_eq!(cache.find("two", 2, index.lines)?, None);
        Ok(())
    }
}
