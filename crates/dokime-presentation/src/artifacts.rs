// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Reader paths and the distinction between gallery media and safe inline previews.

use dokime_protocol::model::{ArtifactMetadata, ArtifactState};
use std::{cmp::Ordering, collections::BTreeMap};

#[derive(Default)]
pub struct Folder<'a> {
    pub folders: BTreeMap<String, Self>,
    pub files: Vec<(String, &'a ArtifactMetadata)>,
}
pub fn tree<'a>(artifacts: impl IntoIterator<Item = &'a ArtifactMetadata>) -> (Folder<'a>, Vec<&'a ArtifactMetadata>) {
    let mut root = Folder::default();
    let mut media = vec![];
    for a in artifacts {
        if media_kind(a).is_some() {
            media.push(a);
        }
        let path = display_path(&a.filename);
        let mut parts = path.split('/');
        let name = parts.next_back().unwrap_or_default();
        let mut folder = &mut root;
        for part in parts {
            folder = folder.folders.entry(part.into()).or_default()
        }
        folder.files.push((name.into(), a))
    }
    sort(&mut root);
    (root, media)
}
fn sort(f: &mut Folder) {
    f.files.sort_by(|(a, x), (b, y)| {
        natural(a, b).then_with(|| x.created_at.map(|t| (t.seconds, t.nanos)).cmp(&y.created_at.map(|t| (t.seconds, t.nanos))))
    });
    f.folders.values_mut().for_each(sort)
}
fn natural(mut a: &str, mut b: &str) -> Ordering {
    while !a.is_empty() && !b.is_empty() {
        let n = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
        let (i, j) = (n(a), n(b));
        let order = if i * j > 0 {
            let (x, y) = (a[..i].trim_start_matches('0'), b[..j].trim_start_matches('0'));
            a = &a[i..];
            b = &b[j..];
            x.len().cmp(&y.len()).then(x.cmp(y))
        } else {
            let (x, y) = (a.chars().next().unwrap(), b.chars().next().unwrap());
            a = &a[x.len_utf8()..];
            b = &b[y.len_utf8()..];
            x.cmp(&y)
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    a.len().cmp(&b.len())
}
pub fn display_path(path: &str) -> String {
    let s = path.trim().replace('\\', "/");
    let s = s.strip_prefix("file:/").map_or(s.as_str(), |s| s.trim_start_matches('/'));
    let s = s.trim_end_matches('/');
    if s.starts_with('/') || s.as_bytes().get(1..3) == Some(b":/") {
        s.rsplit('/').next().unwrap_or_default().into()
    } else {
        s.split('/').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("/")
    }
}
/// `name` followed by the artifact's caption, if it has one.
pub fn titled(name: String, a: &ArtifactMetadata) -> String {
    if a.caption.is_empty() { name } else { format!("{name} · {}", a.caption) }
}
pub fn size(n: u64) -> String {
    match n {
        0..1024 => format!("{n} B"),
        1024..1048576 => format!("{} KiB", n.div_ceil(1024)),
        1048576..1073741824 => format!("{:.1} MiB", n as f64 / 1048576.),
        _ => format!("{:.2} GiB", n as f64 / 1073741824.),
    }
}
fn ext(a: &ArtifactMetadata) -> String {
    a.filename.split(['?', '#']).next().unwrap_or_default().rsplit_once('.').map_or(String::new(), |(_, x)| x.to_ascii_lowercase())
}
fn mime(a: &ArtifactMetadata) -> String {
    a.content_type.as_deref().unwrap_or_default().split(';').next().unwrap_or_default().trim().to_ascii_lowercase()
}
pub fn media_kind(a: &ArtifactMetadata) -> Option<&'static str> {
    match ext(a).as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "svg" => Some("image"),
        "mp4" | "webm" | "mov" | "avi" | "mkv" | "m4v" => Some("video"),
        "wav" | "mp3" | "ogg" | "oga" | "opus" | "flac" | "m4a" | "aac" => Some("audio"),
        _ => ["image", "video", "audio"].into_iter().find(|k| mime(a).starts_with(&format!("{k}/"))),
    }
}
pub fn preview_type(a: &ArtifactMetadata) -> Option<String> {
    if a.state() == ArtifactState::Growing {
        return None;
    }
    let explicit = mime(a);
    if !matches!(explicit.as_str(), "" | "application/octet-stream") {
        return matches!(
            explicit.as_str(),
            "image/avif"
                | "image/bmp"
                | "image/gif"
                | "image/jpeg"
                | "image/png"
                | "image/webp"
                | "video/mp4"
                | "video/mpeg"
                | "video/ogg"
                | "video/webm"
                | "audio/flac"
                | "audio/mp4"
                | "audio/mpeg"
                | "audio/ogg"
                | "audio/wav"
                | "audio/webm"
        )
        .then_some(explicit);
    }
    let e = ext(a);
    Some(match e.as_str() {
        "png" | "gif" | "webp" | "bmp" | "avif" => format!("image/{e}"),
        "jpg" | "jpeg" => "image/jpeg".into(),
        "mp4" | "m4v" => "video/mp4".into(),
        "webm" | "ogg" => format!("video/{e}"),
        "mpeg" | "mpg" => "video/mpeg".into(),
        "wav" | "flac" => format!("audio/{e}"),
        "mp3" => "audio/mpeg".into(),
        "m4a" => "audio/mp4".into(),
        _ => return None,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn files_include_media_and_sort_naturally() {
        let files = ["a/10.txt", "a/2.txt", "x.svg", "y.JPG"].map(|s| ArtifactMetadata { filename: s.into(), ..Default::default() });
        let (root, media) = tree(&files);
        assert_eq!(root.folders["a"].files[0].0, "2.txt");
        assert_eq!(root.files.len(), 2);
        assert_eq!(preview_type(media[0]), None);
        assert_eq!(preview_type(media[1]).as_deref(), Some("image/jpeg"));
    }
}
