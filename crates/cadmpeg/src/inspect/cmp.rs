// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg inspect cmp`: a positional byte comparison of two files, or a
//! member comparison of two ZIP archives or two CFB files.
//!
//! Members are the decompressed ZIP entries, the CFB streams, and the non-root
//! CFB storages. A storage has no payload. The root storage is not a member.
//! Container bytes that do not change the payload — compression method, entry
//! order, timestamps, header offsets, and CFB sector layout — are ignored.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use anyhow::{bail, Context, Result};
use cadmpeg_container::compound::{CompoundEntry, CompoundSnapshot};
use cadmpeg_container::ArchiveSnapshot;
use cadmpeg_core::decode::{
    u64_from_index, DecodeArena, DecodeContext, DecodePolicy, ResourceLimits,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::hash::sha256_hex;

use super::container::{self, shell_quote, ContainerKind};
use super::diff::{self, DiffSummary};
use super::CountLimit;

/// One compared input.
#[derive(Clone, Copy)]
pub(super) struct Input<'a> {
    pub(super) path: &'a Path,
    pub(super) bytes: &'a [u8],
}

/// The container kind both inputs share, from their prefixes.
///
/// A ZIP archive starts with a local file header or, when empty, with the end
/// record.
pub(super) fn shared_container(a: &[u8], b: &[u8]) -> Option<ContainerKind> {
    let kind = |bytes: &[u8]| match container::detect(bytes) {
        ContainerKind::Cfb => Some(ContainerKind::Cfb),
        ContainerKind::Zip
            if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06") =>
        {
            Some(ContainerKind::Zip)
        }
        ContainerKind::Zip => None,
    };
    match (kind(a), kind(b)) {
        (Some(left), Some(right)) if left == right => Some(left),
        _ => None,
    }
}

/// Text and JSON for a byte comparison.
pub(super) struct ByteComparison<'a> {
    pub(super) a: Input<'a>,
    pub(super) b: Input<'a>,
    pub(super) gap: u64,
    pub(super) context: u64,
    pub(super) summary: DiffSummary,
}

impl ByteComparison<'_> {
    pub(super) const fn is_identical(&self) -> bool {
        self.summary.identical()
    }

    pub(super) fn render(&self) -> Result<String> {
        let summary = &self.summary;
        let mut out = format!(
            "a: {} ({} bytes)\nb: {} ({} bytes)\nverdict: {}\n",
            self.a.path.display(),
            summary.len_a(),
            self.b.path.display(),
            summary.len_b(),
            verdict(summary.identical()),
        );
        if summary.identical() {
            return Ok(out);
        }
        if summary.len_a() != summary.len_b() {
            writeln!(
                out,
                "length differs by {} bytes; only the first {} bytes are compared",
                summary.len_a().abs_diff(summary.len_b()),
                summary.compared()
            )?;
        }
        let Some(first) = summary.first() else {
            out.push_str("the common prefix is identical\n");
            return Ok(out);
        };
        writeln!(
            out,
            "first difference: 0x{first:08x} ({first})\ndiffering bytes: {} of {}\nruns (gap {}): {}",
            summary.differing(),
            summary.compared(),
            self.gap,
            summary.run_count
        )?;
        push_runs(&mut out, "  ", summary)?;
        if self.context > 0 {
            push_context(&mut out, self.a.bytes, self.b.bytes, first, self.context)?;
        }
        Ok(out)
    }

    pub(super) fn render_json(&self) -> Result<String> {
        let summary = &self.summary;
        let payload = cadmpeg_core::json!({
            "subcommand": "cmp",
            "mode": "bytes",
            "identical": summary.identical(),
            "gap": self.gap,
            "a": {"path": self.a.path.display().to_string(), "size": summary.len_a()},
            "b": {"path": self.b.path.display().to_string(), "size": summary.len_b()},
            "compared": summary.compared(),
            "differing_bytes": summary.differing(),
            "first_difference": summary.first(),
            "runs": runs_json(summary),
            "total_runs": summary.run_count,
            "runs_truncated": summary.runs().len() < summary.run_count,
        });
        report(&payload)
    }
}

fn verdict(identical: bool) -> &'static str {
    if identical {
        "identical"
    } else {
        "differ"
    }
}

/// One run per line as `0x<start>..0x<end>  <len> bytes`, then the count of
/// runs left out.
fn push_runs(out: &mut String, indent: &str, summary: &DiffSummary) -> std::fmt::Result {
    for run in summary.runs() {
        writeln!(
            out,
            "{indent}0x{:08x}..0x{:08x}  {} bytes",
            run.start(),
            run.end(),
            run.len()
        )?;
    }
    let shown = summary.runs().len();
    if shown < summary.run_count {
        writeln!(
            out,
            "{indent}… {} more runs (raise --max-runs)",
            summary.run_count - shown
        )?;
    }
    Ok(())
}

/// Hex windows of `context` bytes of both inputs around `first`.
fn push_context(out: &mut String, a: &[u8], b: &[u8], first: u64, context: u64) -> Result<()> {
    let start = first - (context / 2).min(first);
    writeln!(out, "a @ 0x{start:x}:")?;
    out.push_str(&super::window(a, start, context)?);
    writeln!(out, "b @ 0x{start:x}:")?;
    out.push_str(&super::window(b, start, context)?);
    Ok(())
}

fn runs_json(summary: &DiffSummary) -> Vec<serde_json::Value> {
    summary
        .runs()
        .iter()
        .map(|run| cadmpeg_core::json!({"start": run.start(), "len": run.len().get()}))
        .collect()
}

fn report(payload: &serde_json::Value) -> Result<String> {
    let mut rendered = crate::commands::reporting::command_report_json("inspect", payload)?;
    rendered.push('\n');
    Ok(rendered)
}

/// One logical member borrowing its payload from a decode arena.
struct Member<'a> {
    kind: MemberKind,
    bytes: Option<&'a [u8]>,
}
/// Which container record a member came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MemberKind {
    /// ZIP entry, including a directory entry.
    Entry,
    /// CFB stream.
    Stream,
    /// CFB storage other than the root.
    Storage,
}

impl MemberKind {
    const fn label(self) -> &'static str {
        match self {
            Self::Entry => "entry",
            Self::Stream => "stream",
            Self::Storage => "storage",
        }
    }
}

/// A member present on only one side.
#[derive(Debug)]
struct Side {
    path: String,
    kind: MemberKind,
    size: Option<u64>,
    sha256: Option<String>,
}

/// A member whose bytes or record kind differ.
#[derive(Debug)]
struct Changed {
    path: String,
    kind_a: MemberKind,
    kind_b: MemberKind,
    size_a: Option<u64>,
    size_b: Option<u64>,
    sha256_a: Option<String>,
    sha256_b: Option<String>,
    summary: DiffSummary,
    /// Hex windows of both payloads around the first difference.
    context: Option<String>,
}

/// Member comparison of two containers of one kind.
#[derive(Debug)]
pub(super) struct Comparison {
    container_kind: &'static str,
    a: String,
    b: String,
    identical: bool,
    unchanged_count: usize,
    gap: u64,
    added: Vec<Side>,
    removed: Vec<Side>,
    changed: Vec<Changed>,
}

/// Run selection for a member comparison.
#[derive(Clone, Copy)]
pub(super) struct RunOptions {
    pub(super) gap: u64,
    pub(super) max_runs: CountLimit,
    pub(super) context: u64,
}

impl Comparison {
    /// Returns true when every member name, kind, and payload matches.
    pub(super) const fn is_identical(&self) -> bool {
        self.identical
    }

    /// Formats the comparison as a text summary.
    ///
    /// Unchanged members are counted and not listed.
    pub(super) fn render(&self) -> Result<String> {
        let mut lines = vec![
            format!("container: {}", self.container_kind),
            format!("a: {}", self.a),
            format!("b: {}", self.b),
            format!(
                "unchanged: {}  changed: {}  added: {}  removed: {}",
                self.unchanged_count,
                self.changed.len(),
                self.added.len(),
                self.removed.len(),
            ),
            format!("verdict: {}", verdict(self.identical)),
        ];
        if !self.added.is_empty() {
            lines.push("added:".to_owned());
            lines.extend(self.added.iter().map(side_line));
        }
        if !self.removed.is_empty() {
            lines.push("removed:".to_owned());
            lines.extend(self.removed.iter().map(side_line));
        }
        let mut out = lines.join("\n");
        out.push('\n');
        if !self.changed.is_empty() {
            writeln!(out, "changed (gap {}):", self.gap)?;
            for member in &self.changed {
                push_changed(&mut out, member)?;
            }
        }
        Ok(out)
    }

    /// Formats the comparison as the JSON command-report envelope.
    pub(super) fn render_json(&self) -> Result<String> {
        let payload = cadmpeg_core::json!({
            "subcommand": "cmp",
            "mode": "members",
            "container_kind": self.container_kind,
            "identical": self.identical,
            "unchanged_count": self.unchanged_count,
            "gap": self.gap,
            "a": {"path": self.a},
            "b": {"path": self.b},
            "added": self.added.iter().map(side_json).collect::<Vec<_>>(),
            "removed": self.removed.iter().map(side_json).collect::<Vec<_>>(),
            "changed": self.changed.iter().map(changed_json).collect::<Vec<_>>(),
        });
        report(&payload)
    }
}

/// Compares the logical members of two containers of kind `kind`.
///
/// # Errors
///
/// Returns an error that names the file when a container does not parse, a
/// member does not open, or a name is duplicated.
pub(super) fn compare(
    a: Input<'_>,
    b: Input<'_>,
    kind: ContainerKind,
    limits: ResourceLimits,
    options: RunOptions,
) -> Result<Comparison> {
    let arena_a = DecodeArena::new();
    let arena_b = DecodeArena::new();
    let left = load_members(a, kind, &arena_a, limits)?;
    let right = load_members(b, kind, &arena_b, limits)?;
    Ok(partition(kind, a, b, &left, &right, options))
}

fn side_line(member: &Side) -> String {
    match (member.size, member.sha256.as_deref()) {
        (Some(size), Some(sha256)) => format!(
            "  {}  {}  size {size}  sha256 {sha256}",
            shell_quote(&member.path),
            member.kind.label(),
        ),
        _ => format!("  {}  {}", shell_quote(&member.path), member.kind.label()),
    }
}

fn format_size(size: Option<u64>) -> String {
    size.map_or_else(|| "-".to_owned(), |value| value.to_string())
}

fn push_changed(out: &mut String, member: &Changed) -> std::fmt::Result {
    let kind = if member.kind_a == member.kind_b {
        member.kind_a.label().to_owned()
    } else {
        format!("{} -> {}", member.kind_a.label(), member.kind_b.label())
    };
    let first = match member.summary.first() {
        Some(offset) => format!("0x{offset:08x}"),
        None => "none".to_owned(),
    };
    writeln!(
        out,
        "  {}  {kind}  size {} -> {}  differ {}  first {first}",
        shell_quote(&member.path),
        format_size(member.size_a),
        format_size(member.size_b),
        member.summary.differing(),
    )?;
    push_runs(out, "    ", &member.summary)?;
    if let Some(sha256_a) = &member.sha256_a {
        writeln!(out, "    sha256 a {sha256_a}")?;
    }
    if let Some(sha256_b) = &member.sha256_b {
        writeln!(out, "    sha256 b {sha256_b}")?;
    }
    if let Some(context) = &member.context {
        out.push_str(context);
    }
    Ok(())
}

fn side_json(member: &Side) -> serde_json::Value {
    cadmpeg_core::json!({
        "path": member.path,
        "kind": member.kind.label(),
        "uncompressed_size": member.size,
        "sha256": member.sha256,
    })
}

fn changed_json(member: &Changed) -> serde_json::Value {
    cadmpeg_core::json!({
        "path": member.path,
        "kind_a": member.kind_a.label(),
        "kind_b": member.kind_b.label(),
        "uncompressed_size_a": member.size_a,
        "uncompressed_size_b": member.size_b,
        "sha256_a": member.sha256_a,
        "sha256_b": member.sha256_b,
        "differing_bytes": member.summary.differing(),
        "first_difference": member.summary.first(),
        "runs": runs_json(&member.summary),
        "total_runs": member.summary.run_count,
        "runs_truncated": member.summary.runs().len() < member.summary.run_count,
    })
}

fn load_members<'a>(
    input: Input<'a>,
    kind: ContainerKind,
    arena: &'a DecodeArena,
    limits: ResourceLimits,
) -> Result<BTreeMap<String, Member<'a>>> {
    let policy = DecodePolicy { limits };
    let (ctx, root) = DecodeContext::from_root_bytes(input.bytes, arena, &policy)?;
    let loaded = match kind {
        ContainerKind::Cfb => cfb_members(&ctx, root),
        ContainerKind::Zip => zip_members(&ctx, root),
    };
    prefer_resource_limit(loaded, ctx.finish_session()).with_context(|| {
        format!(
            "reading {} as a {} container; `--bytes` compares the raw bytes",
            input.path.display(),
            kind.label()
        )
    })
}

fn cfb_members<'a>(
    ctx: &DecodeContext<'a>,
    root: cadmpeg_core::decode::View<'a>,
) -> Result<BTreeMap<String, Member<'a>>> {
    let snapshot = CompoundSnapshot::new(ctx, root)
        .map_err(|error| lift(error, "reading the CFB directory"))?;
    let mut members = BTreeMap::new();
    for entry in snapshot.entries() {
        let name = entry.path().to_owned();
        let member = match entry {
            CompoundEntry::Storage(_) => Member {
                kind: MemberKind::Storage,
                bytes: None,
            },
            CompoundEntry::Stream(stream) => {
                let view = snapshot
                    .open(ctx, stream)
                    .map_err(|error| lift_member(error, "stream", stream.path()))?;
                Member {
                    kind: MemberKind::Stream,
                    bytes: Some(view.window()),
                }
            }
        };
        insert_member(&mut members, name, member)?;
    }
    Ok(members)
}

fn zip_members<'a>(
    ctx: &DecodeContext<'a>,
    root: cadmpeg_core::decode::View<'a>,
) -> Result<BTreeMap<String, Member<'a>>> {
    let snapshot = ArchiveSnapshot::new(ctx, root)
        .map_err(|error| lift(error, "reading the ZIP central directory"))?;
    if let Some(reason) = snapshot.recovery_reason() {
        bail!("reading the ZIP central directory: {reason}");
    }
    let mut members = BTreeMap::new();
    for entry in snapshot.entries() {
        let name = entry.name.clone();
        let view = snapshot
            .open(ctx, &name)
            .map_err(|error| lift_member(error, "entry", &name))?;
        insert_member(
            &mut members,
            name,
            Member {
                kind: MemberKind::Entry,
                bytes: Some(view.window()),
            },
        )?;
    }
    Ok(members)
}

fn insert_member<'a>(
    members: &mut BTreeMap<String, Member<'a>>,
    name: String,
    member: Member<'a>,
) -> Result<()> {
    match members.entry(name) {
        std::collections::btree_map::Entry::Vacant(slot) => {
            slot.insert(member);
            Ok(())
        }
        std::collections::btree_map::Entry::Occupied(slot) => {
            bail!("duplicate member name {}", shell_quote(slot.key()))
        }
    }
}

/// Prefers a resource-limit charge that `finish_session` reports over a
/// member error, so the inspect refusal report names the limit.
fn prefer_resource_limit<T>(loaded: Result<T>, finished: Result<(), CodecError>) -> Result<T> {
    match (loaded, finished) {
        (Err(error), _) if is_resource_limit(&error) => Err(error),
        (_, Err(error @ CodecError::ResourceLimit(_))) => Err(error.into()),
        (loaded, _) => loaded,
    }
}

fn is_resource_limit(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<CodecError>(),
        Some(CodecError::ResourceLimit(_))
    )
}

fn lift(error: CodecError, context: &str) -> anyhow::Error {
    anyhow::Error::from(error).context(context.to_owned())
}

fn lift_member(error: CodecError, kind: &str, name: &str) -> anyhow::Error {
    anyhow::Error::from(error).context(format!("opening {kind} {}", shell_quote(name)))
}

fn partition(
    kind: ContainerKind,
    a: Input<'_>,
    b: Input<'_>,
    left: &BTreeMap<String, Member<'_>>,
    right: &BTreeMap<String, Member<'_>>,
    options: RunOptions,
) -> Comparison {
    let mut unchanged_count = 0usize;
    let mut removed = Vec::new();
    let mut changed = Vec::new();
    for (path, member) in left {
        match right.get(path) {
            None => removed.push(side(path, member)),
            Some(other) => {
                let (left_bytes, right_bytes) = (
                    member.bytes.unwrap_or_default(),
                    other.bytes.unwrap_or_default(),
                );
                let summary = diff::compare(left_bytes, right_bytes, options.gap, options.max_runs);
                if summary.identical() && member.kind == other.kind {
                    unchanged_count += 1;
                } else {
                    let context =
                        summary
                            .first()
                            .filter(|_| options.context > 0)
                            .and_then(|first| {
                                let mut text = String::new();
                                push_context(
                                    &mut text,
                                    left_bytes,
                                    right_bytes,
                                    first,
                                    options.context,
                                )
                                .ok()
                                .map(|()| text)
                            });
                    changed.push(Changed {
                        path: path.clone(),
                        kind_a: member.kind,
                        kind_b: other.kind,
                        size_a: member.bytes.map(|bytes| u64_from_index(bytes.len())),
                        size_b: other.bytes.map(|bytes| u64_from_index(bytes.len())),
                        sha256_a: member.bytes.map(sha256_hex),
                        sha256_b: other.bytes.map(sha256_hex),
                        summary,
                        context,
                    });
                }
            }
        }
    }
    let added = right
        .iter()
        .filter(|(path, _)| !left.contains_key(*path))
        .map(|(path, member)| side(path, member))
        .collect::<Vec<_>>();
    Comparison {
        container_kind: kind.label(),
        a: a.path.display().to_string(),
        b: b.path.display().to_string(),
        identical: removed.is_empty() && added.is_empty() && changed.is_empty(),
        unchanged_count,
        gap: options.gap,
        added,
        removed,
        changed,
    }
}

fn side(path: &str, member: &Member<'_>) -> Side {
    Side {
        path: path.to_owned(),
        kind: member.kind,
        size: member.bytes.map(|bytes| u64_from_index(bytes.len())),
        sha256: member.bytes.map(sha256_hex),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};
    use std::num::NonZeroUsize;
    use std::path::Path;

    use cadmpeg_core::decode::ResourceLimits;
    use cadmpeg_ir::hash::sha256_hex;
    use cadmpeg_test_support::bytes::{put_u16, put_u32};
    use cadmpeg_test_support::compound::compound_fixture;
    use cadmpeg_test_support::zip_fixture::{self, RawEntry};
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, DateTime, ZipWriter};

    use super::{compare, shared_container, Comparison, Input, RunOptions};

    fn limits() -> ResourceLimits {
        ResourceLimits::desktop()
    }

    fn compare_members(
        a: &[u8],
        b: &[u8],
        gap: u64,
        max_runs: Option<NonZeroUsize>,
    ) -> anyhow::Result<Comparison> {
        let kind = shared_container(a, b).expect("one container kind");
        compare(
            Input {
                path: Path::new("a.zip"),
                bytes: a,
            },
            Input {
                path: Path::new("b.zip"),
                bytes: b,
            },
            kind,
            limits(),
            RunOptions {
                gap,
                max_runs,
                context: 0,
            },
        )
    }

    fn compare_ok(a: &[u8], b: &[u8], gap: u64, max_runs: Option<NonZeroUsize>) -> Comparison {
        compare_members(a, b, gap, max_runs).expect("containers compare")
    }

    fn time(year: u16) -> DateTime {
        DateTime::from_date_and_time(year, 6, 15, 12, 0, 0).expect("ZIP timestamp")
    }

    struct Part<'a> {
        name: &'a str,
        bytes: &'a [u8],
        method: CompressionMethod,
        year: u16,
    }

    fn zip_of(parts: &[Part<'_>]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        let mut archive = ZipWriter::new(&mut cursor);
        for part in parts {
            let options = SimpleFileOptions::default()
                .compression_method(part.method)
                .last_modified_time(time(part.year));
            if part.name.ends_with('/') {
                archive
                    .add_directory(part.name, options)
                    .expect("directory entry");
            } else {
                archive.start_file(part.name, options).expect("entry");
                archive.write_all(part.bytes).expect("payload");
            }
        }
        archive.finish().expect("archive");
        cursor.into_inner()
    }

    fn stored<'a>(name: &'a str, bytes: &'a [u8], year: u16) -> Part<'a> {
        Part {
            name,
            bytes,
            method: CompressionMethod::Stored,
            year,
        }
    }

    fn deflated<'a>(name: &'a str, bytes: &'a [u8], year: u16) -> Part<'a> {
        Part {
            name,
            bytes,
            method: CompressionMethod::Deflated,
            year,
        }
    }

    #[test]
    fn repacked_zip_members_match_across_compression_order_and_time() {
        let alpha = vec![0x11u8; 64];
        let beta = b"beta-payload";
        let original = zip_of(&[
            stored("Body[1].dat", &alpha, 1991),
            deflated("Meta/", b"", 1991),
            stored("beta.txt", beta, 1991),
        ]);
        let repacked = zip_of(&[
            deflated("beta.txt", beta, 2024),
            stored("Meta/", b"", 2024),
            deflated("Body[1].dat", &alpha, 2024),
        ]);
        assert_ne!(original, repacked);
        let comparison = compare_ok(&original, &repacked, 8, None);
        assert!(comparison.is_identical());
        assert_eq!(comparison.unchanged_count, 3);
        assert!(comparison.added.is_empty());
        assert!(comparison.removed.is_empty());
        assert!(comparison.changed.is_empty());
        let text = comparison.render().unwrap();
        assert!(text.contains("container: zip"));
        assert!(text.contains("unchanged: 3  changed: 0  added: 0  removed: 0"));
        assert!(text.contains("verdict: identical"));
        assert!(!text.contains("\nadded:"));
        assert!(!text.contains("Body[1].dat"));
    }

    #[test]
    fn empty_zip_archives_match() {
        let empty = zip_of(&[]);
        let comparison = compare_ok(&empty, &zip_of(&[]), 8, None);
        assert!(comparison.is_identical());
        assert_eq!(comparison.unchanged_count, 0);
    }

    #[test]
    fn zip_members_report_added_removed_and_coalesced_runs() {
        let left = zip_of(&[
            stored("keep.txt", b"same", 2001),
            stored("change.txt", b"abcde", 2001),
            stored("gone.txt", b"gone", 2001),
        ]);
        let right = zip_of(&[
            stored("next.txt", b"next", 2002),
            stored("change.txt", b"aXcYe", 2002),
            stored("keep.txt", b"same", 2002),
        ]);
        let comparison = compare_ok(&left, &right, 1, None);
        assert!(!comparison.is_identical());
        assert_eq!(comparison.unchanged_count, 1);
        assert_eq!(comparison.added.len(), 1);
        assert_eq!(comparison.added[0].path, "next.txt");
        assert_eq!(comparison.added[0].size, Some(4));
        assert_eq!(
            comparison.added[0].sha256.as_deref(),
            Some(sha256_hex(b"next").as_str())
        );
        assert_eq!(comparison.removed.len(), 1);
        assert_eq!(comparison.removed[0].path, "gone.txt");
        assert_eq!(
            comparison.removed[0].sha256.as_deref(),
            Some(sha256_hex(b"gone").as_str())
        );
        assert_eq!(comparison.changed.len(), 1);
        let changed = &comparison.changed[0];
        assert_eq!(changed.path, "change.txt");
        assert_eq!(changed.summary.differing(), 2);
        assert_eq!(changed.summary.first(), Some(1));
        assert_eq!(changed.summary.run_count, 1);
        assert_eq!(changed.summary.runs().len(), changed.summary.run_count);
        assert_eq!(changed.summary.runs().len(), 1);
        assert_eq!(
            (
                changed.summary.runs()[0].start(),
                changed.summary.runs()[0].len().get()
            ),
            (1, 3)
        );
        let text = comparison.render().unwrap();
        assert!(text.contains("verdict: differ"));
        assert!(text.contains("  'next.txt'  entry  size 4  sha256"));
        assert!(text.contains("  'gone.txt'  entry  size 4  sha256"));
        assert!(text.contains("changed (gap 1):"));
        assert!(text.contains("first 0x00000001"));
        assert!(text.contains("    0x00000001..0x00000004  3 bytes"));
    }

    #[test]
    fn length_only_member_change_has_no_first_difference() {
        let left = zip_of(&[stored("body.txt", b"hello", 2001)]);
        let right = zip_of(&[stored("body.txt", b"hello!!", 2001)]);
        let comparison = compare_ok(&left, &right, 0, None);
        assert!(!comparison.is_identical());
        let changed = &comparison.changed[0];
        assert_eq!((changed.size_a, changed.size_b), (Some(5), Some(7)));
        assert_eq!(changed.summary.differing(), 0);
        assert_eq!(changed.summary.first(), None);
        assert!(changed.summary.runs().is_empty());
        assert_eq!(changed.summary.run_count, 0);
        assert_eq!(changed.summary.runs().len(), changed.summary.run_count);
        let text = comparison.render().unwrap();
        assert!(text.contains("size 5 -> 7  differ 0  first none"));
    }

    #[test]
    fn max_runs_truncates_member_runs() {
        let left = zip_of(&[stored("body.bin", b"abcdefg", 2001)]);
        let right = zip_of(&[stored("body.bin", b"XbXdXfg", 2001)]);
        let comparison = compare_ok(&left, &right, 0, NonZeroUsize::new(1));
        let changed = &comparison.changed[0];
        assert_eq!(changed.summary.differing(), 3);
        assert_eq!(changed.summary.first(), Some(0));
        assert_eq!(changed.summary.run_count, 3);
        assert!(changed.summary.runs().len() < changed.summary.run_count);
        assert_eq!(changed.summary.runs().len(), 1);
        assert_eq!(
            (
                changed.summary.runs()[0].start(),
                changed.summary.runs()[0].len().get()
            ),
            (0, 1)
        );
        let text = comparison.render().unwrap();
        assert!(text.contains("    … 2 more runs (raise --max-runs)"));
        let value: serde_json::Value =
            serde_json::from_str(&comparison.render_json().expect("json")).expect("parse");
        assert_eq!(value["command"], "inspect");
        assert_eq!(value["subcommand"], "cmp");
        assert_eq!(value["status"], "ok");
        assert!(value["refusal"].is_null());
        assert_eq!(value["ir_version"], cadmpeg_ir::IR_VERSION);
        assert!(value["generator"]
            .as_str()
            .expect("generator")
            .starts_with("cadmpeg "));
        assert_eq!(value["identical"], false);
        assert_eq!(value["container_kind"], "zip");
        assert_eq!(value["gap"], 0);
        assert_eq!(value["changed"][0]["runs_truncated"], true);
        assert_eq!(value["changed"][0]["total_runs"], 3);
        assert_eq!(value["changed"][0]["runs"][0]["start"], 0);
        assert_eq!(value["changed"][0]["first_difference"], 0);
        assert_eq!(value["changed"][0]["kind_a"], "entry");
        assert_eq!(value["changed"][0]["kind_b"], "entry");
    }

    #[test]
    fn duplicate_zip_names_are_an_error() {
        let duplicated = zip_fixture::archive(&[
            RawEntry::stored("a.txt", b"one"),
            RawEntry::stored("a.txt", b"two"),
        ]);
        let single = zip_of(&[stored("a.txt", b"one", 2001)]);
        let error = compare_members(&duplicated, &single, 0, None).expect_err("duplicate names");
        let message = format!("{error:#}");
        assert!(message.contains("duplicate"), "{message}");
    }

    #[test]
    fn cfb_streams_match_until_a_payload_byte_changes() {
        let original = compound_fixture();
        let comparison = compare_ok(&original, &compound_fixture(), 8, None);
        assert!(comparison.is_identical());
        assert_eq!(comparison.container_kind, "cfb");
        assert_eq!(comparison.unchanged_count, 1);

        let mut changed = compound_fixture();
        changed[1024] = 0x5b;
        let comparison = compare_ok(&original, &changed, 0, None);
        assert!(!comparison.is_identical());
        assert_eq!(comparison.unchanged_count, 0);
        assert!(comparison.added.is_empty());
        assert!(comparison.removed.is_empty());
        assert_eq!(comparison.changed.len(), 1);
        let member = &comparison.changed[0];
        assert_eq!(member.path, "Payload");
        assert_eq!(member.kind_a.label(), "stream");
        assert_eq!((member.size_a, member.size_b), (Some(4096), Some(4096)));
        assert_eq!(member.summary.differing(), 1);
        assert_eq!(member.summary.first(), Some(0));
        assert_eq!(
            (
                member.summary.runs()[0].start(),
                member.summary.runs()[0].len().get()
            ),
            (0, 1)
        );
        assert_ne!(member.sha256_a, member.sha256_b);
        let payload = [0x5a; 4096];
        assert_eq!(
            member.sha256_a.as_deref(),
            Some(sha256_hex(&payload).as_str())
        );
    }

    #[test]
    fn cfb_storage_addition_is_reported() {
        let with_storage = cfb_with_notes_storage();
        let comparison = compare_ok(&compound_fixture(), &with_storage, 8, None);
        assert!(!comparison.is_identical());
        assert_eq!(comparison.unchanged_count, 1);
        assert!(comparison.removed.is_empty());
        assert!(comparison.changed.is_empty());
        assert_eq!(comparison.added.len(), 1);
        assert_eq!(comparison.added[0].path, "Notes");
        assert_eq!(comparison.added[0].kind.label(), "storage");
        assert_eq!(comparison.added[0].size, None);
        assert_eq!(comparison.added[0].sha256, None);
        let text = comparison.render().unwrap();
        assert!(text.contains("  'Notes'  storage\n"), "{text}");
        let json: serde_json::Value =
            serde_json::from_str(&comparison.render_json().expect("json")).expect("parse");
        assert!(json["added"][0]["uncompressed_size"].is_null());
        assert!(json["added"][0]["sha256"].is_null());
    }

    #[test]
    fn cfb_storage_versus_empty_stream_is_reported_as_changed() {
        let with_storage = cfb_with_notes_storage();
        let with_empty_stream = cfb_with_empty_notes_stream();
        let comparison = compare_ok(&with_storage, &with_empty_stream, 8, None);
        assert!(!comparison.is_identical());
        assert_eq!(comparison.unchanged_count, 1);
        assert!(comparison.added.is_empty());
        assert!(comparison.removed.is_empty());
        assert_eq!(comparison.changed.len(), 1);
        let changed = &comparison.changed[0];
        assert_eq!(changed.path, "Notes");
        assert_eq!(
            (changed.kind_a.label(), changed.kind_b.label()),
            ("storage", "stream")
        );
        assert_eq!((changed.size_a, changed.size_b), (None, Some(0)));
        assert_eq!(changed.sha256_a, None);
        assert_eq!(changed.sha256_b.as_deref(), Some(sha256_hex(&[]).as_str()));
        assert_eq!(changed.summary.differing(), 0);
        assert_eq!(changed.summary.first(), None);
        let text = comparison.render().unwrap();
        assert!(
            text.contains("  'Notes'  storage -> stream  size - -> 0  differ 0  first none"),
            "{text}"
        );
    }

    #[test]
    fn truncated_zip_prefix_is_rejected_and_names_the_file() {
        let error = compare_members(b"PK\x03\x04", &zip_of(&[]), 8, None)
            .expect_err("truncated ZIP must not compare as valid empty archive");
        let message = format!("{error:#}");
        assert!(message.contains("ZIP central directory"), "{message}");
        assert!(
            message.contains("reading a.zip as a zip container"),
            "{message}"
        );
    }

    #[test]
    fn zip_and_cfb_share_no_container_kind() {
        assert!(shared_container(&zip_of(&[]), &compound_fixture()).is_none());
        assert!(shared_container(&compound_fixture(), &zip_of(&[])).is_none());
        assert!(shared_container(b"plain text", b"plain text").is_none());
    }

    /// Adds an empty `Notes` storage as the left sibling of `Payload`.
    fn cfb_with_notes_storage() -> Vec<u8> {
        cfb_with_notes_entry(1)
    }

    /// Adds a zero-byte `Notes` stream as the left sibling of `Payload`.
    fn cfb_with_empty_notes_stream() -> Vec<u8> {
        cfb_with_notes_entry(2)
    }

    fn cfb_with_notes_entry(object_type: u8) -> Vec<u8> {
        const SECTOR: usize = 512;
        const ENTRY: usize = 128;
        const END_OF_CHAIN: u32 = 0xffff_fffe;
        let mut file = compound_fixture();
        let payload = SECTOR + ENTRY;
        put_u32(&mut file, payload + 68, 2);
        let notes = SECTOR + 2 * ENTRY;
        for (index, unit) in "Notes".encode_utf16().enumerate() {
            put_u16(&mut file, notes + index * 2, unit);
        }
        put_u16(&mut file, notes + 64, 12);
        file[notes + 66] = object_type;
        put_u32(&mut file, notes + 116, END_OF_CHAIN);
        file
    }
}
