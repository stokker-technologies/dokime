/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Observers That Follow Source Files: Complete Text Lines Matched Against Named Patterns, or Raw Bytes

/* === Modules === */

/* === Re-Exports === */

pub use prost::bytes::Bytes;

/* === Imports === */

// Standard Library Imports
use std::any::TypeId;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::{mem, time::Duration};

// Third Party Imports
use prost_types::field_descriptor_proto::{Label, Type};
use prost_types::{DescriptorProto, FieldDescriptorProto, FileDescriptorProto, FileDescriptorSet, MessageOptions};
use regex::Regex;

// Local Imports
use crate::fields::FieldExpression;
use crate::plugin::FollowedChunk;
use crate::rows::{Named, Record, Row, RowField};
use crate::stream::{self, Observer, Sampler, Schedule, Streams};
use crate::{CaptureGapReason, Error, Result, Source, authoring, operations};

/* === Constants === */

/// An Unfinished Line Is Emitted Once It Holds This Many Bytes, So a File Without Newlines Never Stalls.
const LINE_LIMIT_BYTES: usize = 1 << 20;

/* === Macros === */

/* === Type Aliases === */

/// Follows Whose Sampling Period Ended; a Stop Hook Cannot Reach the Host, So the Plugin's Next Follower Sample Closes Them.
pub(crate) type Retired = Arc<Mutex<Vec<u64>>>;

type Patterns = Arc<[(&'static str, Regex)]>;

/* === Structs === */

/// One Complete Line a Followed File Gained, Without Its Line Ending.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub path: String,
    pub text: String,
}

/// One Pattern Hit: the Pattern's Name, the File and Line It Matched, and the Named Groups That Took Part.
#[derive(Clone, PartialEq, prost::Message)]
pub struct LogMatch {
    #[prost(string, tag = "1")]
    pub pattern: String,
    #[prost(string, tag = "2")]
    pub file: String,
    #[prost(string, tag = "3")]
    pub line: String,
    #[prost(map = "string, string", tag = "4")]
    pub groups: HashMap<String, String>,
}

/// What a text observer samples: how many pattern hits the new lines held.
#[derive(dokime::Stream)]
#[dokime(package = "dokime.sdk")]
pub struct LogHits {
    #[dokime(label = "Matches")]
    pub hits: i64,
}

/// A Host Follow Opened on the First Sample and Retired When Sampling Stops.
struct Follow {
    id: Option<u64>,
    retired: Retired,
}

/// Each Followed File's Bytes After Its Last Complete Line.
#[derive(Default)]
struct Lines(HashMap<String, Vec<u8>>);

struct Text<T> {
    observer: T,
    follow: Follow,
    lines: Lines,
}

struct Binary<T> {
    observer: T,
    follow: Follow,
}

/* === Enums === */

/* === Traits === */

/// An observer over the complete lines its source files gain; each sample answers the number of pattern hits.
///
/// Lines decode lossily as UTF-8. By default every hit of a `PATTERNS` regular expression becomes one record of
/// `matches()`; override `sample` to handle the lines another way.
pub trait TextObserver: Schedule + Sized {
    /// The identifier and label of its stream; by default the observer's own name.
    const IDENTIFIER: Option<&'static str> = None;
    const LABEL: Option<&'static str> = None;
    /// Pattern names with the regular expressions searched in every line.
    const PATTERNS: &'static [(&'static str, &'static str)] = &[];

    /// The files this observer follows.
    fn source(&self) -> Source;

    fn sample(&mut self, ctx: &operations::Context, lines: Vec<Line>) -> impl Future<Output = Result<LogHits>> {
        record_matches::<Self>(ctx, lines)
    }

    /// The hits this observer samples, as in `DeviceLog::stream().field(LogHits::hits())`.
    fn stream() -> Named<LogHits> {
        let label = Self::LABEL.map_or_else(authoring::type_label::<Self>, str::to_owned);
        LogHits::named(label, Self::IDENTIFIER.map_or_else(|| authoring::code_name::<Self>(false), str::to_owned))
    }

    /// The matches this observer writes, as in `ctx.records(DeviceLog::matches())`.
    fn matches() -> Named<LogMatch> {
        let stream = Self::stream();
        LogMatch::named(format!("{} Match", stream.label()), format!("{}.match", stream.identifier()))
    }
}

/// An observer over the bytes its one source file gained since the previous sample.
pub trait BinaryObserver: Schedule + Sized {
    type Streams: Streams;

    /// The streams this observer feeds; override it to feed `Rail::named(...)` instead of `Rail::stream()`.
    fn streams() -> <Self::Streams as Streams>::Names {
        Self::Streams::names()
    }

    /// The one file this observer follows: a path without includes, or `newest()` of one include.
    fn source(&self) -> Source;

    fn sample(&mut self, ctx: &operations::Context, data: Bytes) -> impl Future<Output = Result<Self::Streams>>;
}

/* === Implementations === */

impl ::harmos::sdk::Message for LogMatch {
    fn name() -> String {
        "dokime.sdk.LogMatch".into()
    }
    // The Descriptor Python's Model Builds: Fields in Order and `groups` as a String Map.
    fn types() -> FileDescriptorSet {
        let field = |name: &str, number, label: Label, kind: Type, type_name: Option<&str>| FieldDescriptorProto {
            name: Some(name.into()),
            number: Some(number),
            label: Some(label as i32),
            r#type: Some(kind as i32),
            type_name: type_name.map(str::to_owned),
            ..Default::default()
        };
        let text = |name, number| field(name, number, Label::Optional, Type::String, None);
        let groups = DescriptorProto {
            name: Some("GroupsEntry".into()),
            field: vec![text("key", 1), text("value", 2)],
            options: Some(MessageOptions {
                map_entry: Some(true),
                ..Default::default()
            }),
            ..Default::default()
        };
        let message = DescriptorProto {
            name: Some("LogMatch".into()),
            field: vec![
                text("pattern", 1),
                text("file", 2),
                text("line", 3),
                field("groups", 4, Label::Repeated, Type::Message, Some(".dokime.sdk.LogMatch.GroupsEntry")),
            ],
            nested_type: vec![groups],
            ..Default::default()
        };
        FileDescriptorSet {
            file: vec![FileDescriptorProto {
                name: Some("dokime/sdk/LogMatch.proto".into()),
                package: Some("dokime.sdk".into()),
                syntax: Some("proto3".into()),
                message_type: vec![message],
                ..Default::default()
            }],
        }
    }
}

impl crate::Message for LogMatch {}

// Written Out Because a Derived Row Has No Map Field.
impl Row for LogMatch {
    const IDENTIFIER: Option<&'static str> = None;
    const LABEL: Option<&'static str> = None;
    const FIELDS: &'static [RowField] = &[
        RowField {
            identifier: "pattern",
            label: "Pattern",
            unit: "",
        },
        RowField {
            identifier: "file",
            label: "File",
            unit: "",
        },
        RowField {
            identifier: "line",
            label: "Line",
            unit: "",
        },
        RowField {
            identifier: "groups",
            label: "Groups",
            unit: "",
        },
    ];
    const RECORD: bool = true;
}

impl Record for LogMatch {}

impl LogMatch {
    pub fn pattern() -> FieldExpression<String> {
        Self::reference("pattern")
    }
    pub fn file() -> FieldExpression<String> {
        Self::reference("file")
    }
    pub fn line() -> FieldExpression<String> {
        Self::reference("line")
    }
    /// The named groups; `groups().detail("code")` reads one.
    pub fn groups() -> FieldExpression<HashMap<String, String>> {
        Self::reference("groups")
    }
}

impl Follow {
    fn new(retired: &Retired) -> Self {
        Self { id: None, retired: retired.clone() }
    }

    /// The Bytes the Source Gained Since the Previous Read, After Closing the Follows Ended Sampling Periods Left.
    async fn read(&mut self, ctx: &operations::Context, source: impl FnOnce() -> Source) -> Result<Vec<FollowedChunk>> {
        let follows = ctx.host().files.follows;
        loop {
            let Some(retired) = self.retired.lock().map_err(|_| poisoned())?.pop() else { break };
            follows.close(retired).await?;
        }
        let id = match self.id {
            Some(id) => id,
            None => *self.id.insert(follows.open(source()).await?),
        };
        follows.read(id).await
    }

    fn retire(&mut self) -> Result<()> {
        if let Some(id) = self.id.take() {
            self.retired.lock().map_err(|_| poisoned())?.push(id);
        }
        Ok(())
    }
}

impl Lines {
    /// Complete Lines per File; a Truncated or Replaced File Drops Its Partial Line.
    fn split(&mut self, chunks: Vec<FollowedChunk>) -> Vec<Line> {
        let mut lines = Vec::new();
        for chunk in chunks {
            let restarted = matches!(chunk.change(), CaptureGapReason::Truncated | CaptureGapReason::Replaced);
            let partial = self.0.entry(chunk.path.clone()).or_default();
            if restarted {
                partial.clear();
            }
            partial.extend_from_slice(&chunk.data);
            let line = |text: &[u8]| Line {
                path: chunk.path.clone(),
                text: String::from_utf8_lossy(text).into_owned(),
            };
            if let Some(end) = partial.iter().rposition(|&byte| byte == b'\n') {
                let rest = partial.split_off(end + 1);
                let complete = mem::replace(partial, rest);
                lines.extend(complete[..end].split(|&byte| byte == b'\n').map(|text| line(text.strip_suffix(b"\r").unwrap_or(text))));
            }
            if partial.len() >= LINE_LIMIT_BYTES {
                lines.push(line(&mem::take(partial)));
            }
        }
        lines
    }
}

impl<T: TextObserver> Schedule for Text<T> {
    const INTERVAL: Duration = T::INTERVAL;
    const INTERVAL_SETTING: &'static str = T::INTERVAL_SETTING;
    const STRICT: bool = T::STRICT;

    async fn close(&mut self) -> Result<()> {
        self.follow.retire()?;
        self.observer.close().await
    }
}

impl<T: TextObserver> Observer for Text<T> {
    type Streams = LogHits;

    async fn sample(&mut self, ctx: &operations::Context) -> Result<LogHits> {
        let chunks = self.follow.read(ctx, || self.observer.source()).await?;
        let lines = self.lines.split(chunks);
        self.observer.sample(ctx, lines).await
    }
}

impl<T: BinaryObserver> Schedule for Binary<T> {
    const INTERVAL: Duration = T::INTERVAL;
    const INTERVAL_SETTING: &'static str = T::INTERVAL_SETTING;
    const STRICT: bool = T::STRICT;

    async fn close(&mut self) -> Result<()> {
        self.follow.retire()?;
        self.observer.close().await
    }
}

impl<T: BinaryObserver> Observer for Binary<T> {
    type Streams = T::Streams;

    async fn sample(&mut self, ctx: &operations::Context) -> Result<T::Streams> {
        let chunks = self.follow.read(ctx, || self.observer.source()).await?;
        let data = chunks.into_iter().map(|chunk| chunk.data).collect::<Vec<_>>().concat();
        self.observer.sample(ctx, Bytes::from(data)).await
    }
}

/* === Public Functions === */

/// Declare a Text Observer, Refusing a Pattern That Does Not Compile.
pub(crate) fn text_observer<T: TextObserver + Default>(retired: &Retired) -> Result<(Sampler, stream::Registration)> {
    patterns::<T>()?;
    let retired = retired.clone();
    stream::observer(T::stream(), move || Text {
        observer: T::default(),
        follow: Follow::new(&retired),
        lines: Lines::default(),
    })
}

/// Declare a Binary Observer, Refusing a Source That Can Select More Than One File.
pub(crate) fn binary_observer<T: BinaryObserver + Default>(retired: &Retired) -> Result<(Sampler, stream::Registration)> {
    // Newest Keeps One File per Include, So Only a Single Include Narrows to One File.
    let source = T::default().source();
    if !source.include.is_empty() && !(source.newest && source.include.len() == 1) {
        return Err(Error::Invalid(format!(
            "Declare Binary Observer {}: Give It One File, a Path Without Includes or newest With One Include",
            authoring::type_label::<T>()
        )));
    }
    let retired = retired.clone();
    stream::observer(T::streams(), move || Binary {
        observer: T::default(),
        follow: Follow::new(&retired),
    })
}

/* === Private Functions === */

/// Record One `LogMatch` per Pattern Hit, With the Named Groups That Took Part, and Count the Hits.
async fn record_matches<T: TextObserver>(ctx: &operations::Context, lines: Vec<Line>) -> Result<LogHits> {
    if lines.is_empty() {
        return Ok(LogHits { hits: 0 });
    }
    let (patterns, record) = (patterns::<T>()?, T::matches());
    let mut hits = 0;
    for line in &lines {
        for (name, pattern) in patterns.iter() {
            let Some(found) = pattern.captures(&line.text) else { continue };
            let groups = pattern
                .capture_names()
                .flatten()
                .filter_map(|group| found.name(group).map(|value| (group.to_owned(), value.as_str().to_owned())))
                .collect();
            let hit = LogMatch {
                pattern: (*name).into(),
                file: line.path.clone(),
                line: line.text.clone(),
                groups,
            };
            ctx.record_as(&record, hit).await?;
            hits += 1;
        }
    }
    Ok(LogHits { hits })
}

/// Each Text Observer Type's Patterns, Compiled Once.
fn patterns<T: TextObserver>() -> Result<Patterns> {
    static COMPILED: LazyLock<Mutex<HashMap<TypeId, Patterns>>> = LazyLock::new(Mutex::default);
    let mut compiled = COMPILED.lock().map_err(|_| poisoned())?;
    if let Some(patterns) = compiled.get(&TypeId::of::<T>()) {
        return Ok(patterns.clone());
    }
    let patterns = T::PATTERNS
        .iter()
        .map(|&(name, pattern)| {
            Regex::new(pattern).map(|regex| (name, regex)).map_err(|error| {
                Error::Invalid(format!(
                    "Declare Text Observer {}: Supply a Valid Regular Expression for {name}: {error}",
                    T::stream().identifier()
                ))
            })
        })
        .collect::<Result<Patterns>>()?;
    compiled.insert(TypeId::of::<T>(), patterns.clone());
    Ok(patterns)
}

fn poisoned() -> Error {
    Error::Invalid("Follow Source Files: Restart the Plugin After a Panicked Sample".into())
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{BinaryObserver, Bytes, LINE_LIMIT_BYTES, Lines, LogMatch, TextObserver};
    use crate::plugin::FollowedChunk;
    use crate::stream::{ObserverType, Schedule};
    use crate::templates::Line;
    use crate::{CaptureGapReason, Plugin, RecordContracts, Result, Source, operations};

    #[derive(dokime::Stream)]
    struct TraceSize {
        #[dokime(label = "Size", unit = "B")]
        size: u64,
    }

    #[derive(Default)]
    struct HTTPErrorLogObserver;

    #[derive(Default)]
    struct BrokenObserver;

    #[derive(Default)]
    struct TraceObserver;

    impl Schedule for HTTPErrorLogObserver {}

    impl TextObserver for HTTPErrorLogObserver {
        const PATTERNS: &'static [(&'static str, &'static str)] = &[("error", r"ERROR (?P<code>\d+)")];

        fn source(&self) -> Source {
            Source {
                include: vec!["*.log".into()],
                ..Source::plugin("/var/log")
            }
        }
    }

    impl Schedule for BrokenObserver {}

    impl TextObserver for BrokenObserver {
        const PATTERNS: &'static [(&'static str, &'static str)] = &[("open", "(")];

        fn source(&self) -> Source {
            Source::plugin("/var/log/device.log")
        }
    }

    impl Schedule for TraceObserver {}

    impl BinaryObserver for TraceObserver {
        type Streams = TraceSize;

        fn source(&self) -> Source {
            Source {
                include: vec!["*.bin".into()],
                ..Source::plugin("/var/trace")
            }
        }

        async fn sample(&mut self, _: &operations::Context, data: Bytes) -> Result<TraceSize> {
            Ok(TraceSize { size: data.len() as u64 })
        }
    }

    fn chunk(path: &str, data: &[u8], change: Option<CaptureGapReason>) -> FollowedChunk {
        FollowedChunk {
            path: path.into(),
            data: data.to_vec(),
            change: change.map(|change| change as i32),
        }
    }

    fn lines(path: &str, texts: &[&str]) -> Vec<Line> {
        texts.iter().map(|text| Line { path: path.into(), text: (*text).into() }).collect()
    }

    #[test]
    fn lines_split_per_file_and_hold_partial_lines_until_their_end_arrives() {
        let mut split = Lines::default();
        // Each File Keeps Its Own Partial Line, and a Line Ending Loses Its Carriage Return.
        let first = split.split(vec![chunk("a.log", b"one\r\ntw", None), chunk("b.log", b"x\n", None)]);
        assert_eq!(first, [lines("a.log", &["one"]), lines("b.log", &["x"])].concat());
        assert_eq!(split.split(vec![chunk("a.log", b"o\n\nthr", None)]), lines("a.log", &["two", ""]));
        // A Character Split Across Reads Decodes Whole; Invalid Bytes Decode Lossily.
        assert_eq!(split.split(vec![chunk("a.log", b"ee \xC3", None)]), []);
        assert_eq!(split.split(vec![chunk("a.log", b"\xA9 \xFF\n", None)]), lines("a.log", &["three \u{e9} \u{fffd}"]));
        // An Unfinished Line Is Emitted Once It Holds the Limit, So a File Without Newlines Never Stalls.
        let long = "x".repeat(LINE_LIMIT_BYTES);
        assert_eq!(split.split(vec![chunk("c.log", &long.as_bytes()[1..], None)]), []);
        assert_eq!(split.split(vec![chunk("c.log", b"x", None)]), lines("c.log", &[&long]));
    }

    #[test]
    fn truncated_or_replaced_files_drop_their_partial_line() {
        let mut split = Lines::default();
        assert_eq!(split.split(vec![chunk("a.log", b"stale", None), chunk("b.log", b"kept", None)]), []);
        let restarted = vec![
            chunk("a.log", b"fresh\n", Some(CaptureGapReason::Truncated)),
            chunk("b.log", b" line\n", Some(CaptureGapReason::Vanished)),
        ];
        assert_eq!(split.split(restarted), [lines("a.log", &["fresh"]), lines("b.log", &["kept line"])].concat());
        assert_eq!(split.split(vec![chunk("a.log", b"old", None)]), []);
        assert_eq!(split.split(vec![chunk("a.log", b"new\n", Some(CaptureGapReason::Replaced))]), lines("a.log", &["new"]));
    }

    #[test]
    fn text_observers_declare_their_match_record_under_the_python_identity() -> Result<()> {
        let declarations = Plugin {
            identifier: "probe".into(),
            observers: vec![ObserverType::text::<HTTPErrorLogObserver>()],
            ..Plugin::of::<()>("1.0.0")
        }
        .declarations()?;
        assert!(declarations.streams.iter().any(|stream| stream.id == "probe.http_error_log_observer"));
        let section = declarations.sections.iter().find(|section| section.r#type.ends_with(".RecordContracts")).expect("Records");
        let records = <RecordContracts as prost::Message>::decode(section.payload.as_slice()).expect("Record Contracts");
        // Python Declares f"{build_identifier('HTTPErrorLogObserver', prefix='probe', class_name=True)}.match".
        let metadata = records.records[0].metadata.as_ref().expect("Record Metadata");
        assert_eq!(metadata.identifier, "probe.http_error_log_observer.match");
        assert_eq!(metadata.label, "HTTP Error Log Observer Match");
        assert_eq!(records.records[0].message, <LogMatch as ::harmos::sdk::Message>::name());
        // A Pattern That Does Not Compile Fails the Declaration.
        assert!(
            Plugin {
                identifier: "probe".into(),
                observers: vec![ObserverType::text::<BrokenObserver>()],
                ..Plugin::of::<()>("1.0.0")
            }
            .declarations()
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn binary_observers_refuse_sources_that_can_select_several_files() {
        assert!(
            Plugin {
                identifier: "probe".into(),
                observers: vec![ObserverType::binary::<TraceObserver>()],
                ..Plugin::of::<()>("1.0.0")
            }
            .declarations()
            .is_err()
        );
    }
}
