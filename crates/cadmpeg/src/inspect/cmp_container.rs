// SPDX-License-Identifier: Apache-2.0
//! Logical comparison of two ZIP archives or two CFB files.
//!
//! Members are the decompressed ZIP entries, the CFB streams, and the non-root
//! CFB storages. A storage has no payload. The root storage is not a member.
//! Container bytes that do not change the payload — compression method, entry
//! order, timestamps, header offsets, and CFB sector layout — are ignored.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{bail, Result};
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
    name: String,
    kind: MemberKind,
    size: Option<u64>,
    sha256: Option<String>,
}

/// One coalesced differing span inside a changed member.
#[derive(Debug)]
struct Run {
    start: u64,
    len: u64,
}

/// A member whose bytes or record kind differ.
#[derive(Debug)]
struct Changed {
    name: String,
    kind_a: MemberKind,
    kind_b: MemberKind,
    size_a: Option<u64>,
    size_b: Option<u64>,
    sha256_a: Option<String>,
    sha256_b: Option<String>,
    differing_bytes: u64,
    first_diff: Option<u64>,
    runs: Vec<Run>,
    runs_truncated: bool,
    total_runs: usize,
}

/// Member comparison of two containers of one kind.
#[derive(Debug)]
pub(super) struct Comparison {
    container_kind: &'static str,
    identical: bool,
    unchanged_count: usize,
    gap: u64,
    added: Vec<Side>,
    removed: Vec<Side>,
    changed: Vec<Changed>,
}

impl Comparison {
    /// Returns true when every member name, kind, and payload matches.
    pub(super) const fn is_identical(&self) -> bool {
        self.identical
    }
}

/// Compares the logical members of `a` and `b`.
///
/// # Errors
///
/// Returns an error when the containers have different kinds, a container does
/// not parse, a member does not open, or a name is duplicated.
pub(super) fn compare(
    a: &[u8],
    b: &[u8],
    limits: ResourceLimits,
    gap: u64,
    max_runs: CountLimit,
) -> Result<Comparison> {
    let kind = match (container::detect(a), container::detect(b)) {
        (ContainerKind::Zip, ContainerKind::Zip) => ContainerKind::Zip,
        (ContainerKind::Cfb, ContainerKind::Cfb) => ContainerKind::Cfb,
        (ContainerKind::Zip, ContainerKind::Cfb) | (ContainerKind::Cfb, ContainerKind::Zip) => {
            bail!("cannot compare a zip container with a cfb container");
        }
    };
    let arena_a = DecodeArena::new();
    let arena_b = DecodeArena::new();
    let left = load_members(a, &arena_a, limits)?;
    let right = load_members(b, &arena_b, limits)?;
    Ok(partition(kind, &left, &right, gap, max_runs))
}

/// Formats the comparison as the JSON command-report envelope.
///
/// # Errors
///
/// Returns an error when the report does not serialize.
pub(super) fn render_json(comparison: &Comparison) -> Result<String> {
    let payload = cadmpeg_core::json!({
        "subcommand": "cmp-container",
        "container_kind": comparison.container_kind,
        "identical": comparison.identical,
        "unchanged_count": comparison.unchanged_count,
        "gap": comparison.gap,
        "added": comparison.added.iter().map(added_json).collect::<Vec<_>>(),
        "removed": comparison.removed.iter().map(removed_json).collect::<Vec<_>>(),
        "changed": comparison.changed.iter().map(changed_json).collect::<Vec<_>>(),
    });
    let mut rendered = crate::commands::reporting::command_report_json("inspect", &payload)?;
    rendered.push('\n');
    Ok(rendered)
}

/// Formats the comparison as a text summary.
///
/// Unchanged members are counted and not listed.
pub(super) fn render(comparison: &Comparison, a: &Path, b: &Path) -> String {
    let verdict = if comparison.identical {
        "identical"
    } else {
        "differ"
    };
    let mut lines = vec![
        format!("container: {}", comparison.container_kind),
        format!("a: {}", a.display()),
        format!("b: {}", b.display()),
        format!(
            "unchanged: {}  changed: {}  added: {}  removed: {}",
            comparison.unchanged_count,
            comparison.changed.len(),
            comparison.added.len(),
            comparison.removed.len(),
        ),
        format!("verdict: {verdict}"),
    ];
    if !comparison.added.is_empty() {
        lines.push("added:".to_owned());
        for member in &comparison.added {
            lines.push(side_line(member));
        }
    }
    if !comparison.removed.is_empty() {
        lines.push("removed:".to_owned());
        for member in &comparison.removed {
            lines.push(side_line(member));
        }
    }
    if !comparison.changed.is_empty() {
        lines.push(format!("changed (gap {}):", comparison.gap));
        for member in &comparison.changed {
            lines.extend(changed_lines(member));
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn side_line(member: &Side) -> String {
    match (member.size, member.sha256.as_deref()) {
        (Some(size), Some(sha256)) => format!(
            "  {}  {}  size {size}  sha256 {sha256}",
            shell_quote(&member.name),
            member.kind.label(),
        ),
        _ => format!("  {}  {}", shell_quote(&member.name), member.kind.label()),
    }
}

fn format_size(size: Option<u64>) -> String {
    size.map_or_else(|| "-".to_owned(), |value| value.to_string())
}

fn changed_lines(member: &Changed) -> Vec<String> {
    let kind = if member.kind_a == member.kind_b {
        member.kind_a.label().to_owned()
    } else {
        format!("{} -> {}", member.kind_a.label(), member.kind_b.label())
    };
    let first = match member.first_diff {
        Some(offset) => format!("0x{offset:08x}"),
        None => "none".to_owned(),
    };
    let mut lines = vec![format!(
        "  {}  {kind}  size {} -> {}  differ {}  first {first}",
        shell_quote(&member.name),
        format_size(member.size_a),
        format_size(member.size_b),
        member.differing_bytes,
    )];
    for run in &member.runs {
        lines.push(run_line(run));
    }
    if member.runs_truncated {
        lines.push(format!(
            "    … {} more runs (raise --max-runs)",
            member.total_runs - member.runs.len()
        ));
    }
    if let Some(sha256_a) = &member.sha256_a {
        lines.push(format!("    sha256 a {sha256_a}"));
    }
    if let Some(sha256_b) = &member.sha256_b {
        lines.push(format!("    sha256 b {sha256_b}"));
    }
    lines
}

fn run_line(run: &Run) -> String {
    match run.start.checked_add(run.len) {
        Some(end) => format!("    [0x{:08x}..0x{end:08x})", run.start),
        None => format!("    [0x{:08x} + {})", run.start, run.len),
    }
}

fn added_json(member: &Side) -> serde_json::Value {
    cadmpeg_core::json!({
        "name": member.name,
        "kind": member.kind.label(),
        "size_b": member.size,
        "sha256_b": member.sha256,
    })
}

fn removed_json(member: &Side) -> serde_json::Value {
    cadmpeg_core::json!({
        "name": member.name,
        "kind": member.kind.label(),
        "size_a": member.size,
        "sha256_a": member.sha256,
    })
}

fn changed_json(member: &Changed) -> serde_json::Value {
    let runs = member
        .runs
        .iter()
        .map(|run| cadmpeg_core::json!({"start": run.start, "len": run.len}))
        .collect::<Vec<_>>();
    cadmpeg_core::json!({
        "name": member.name,
        "kind_a": member.kind_a.label(),
        "kind_b": member.kind_b.label(),
        "size_a": member.size_a,
        "size_b": member.size_b,
        "sha256_a": member.sha256_a,
        "sha256_b": member.sha256_b,
        "differing_bytes": member.differing_bytes,
        "first_diff": member.first_diff,
        "runs": runs,
        "runs_truncated": member.runs_truncated,
        "total_runs": member.total_runs,
    })
}

fn load_members<'a>(
    bytes: &'a [u8],
    arena: &'a DecodeArena,
    limits: ResourceLimits,
) -> Result<BTreeMap<String, Member<'a>>> {
    let policy = DecodePolicy { limits };
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, arena, &policy)?;
    let loaded = match container::detect(bytes) {
        ContainerKind::Cfb => cfb_members(&ctx, root),
        ContainerKind::Zip => zip_members(&ctx, root),
    };
    prefer_resource_limit(loaded, ctx.finish_session())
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

/// Keeps a resource-limit error as the outermost `anyhow` error.
///
/// `finish_session` reports a charge that member opening returned and a charge
/// that opening swallowed. Either one must stay a `CodecError::ResourceLimit`
/// so the inspect refusal report can downcast it.
fn prefer_resource_limit<T>(loaded: Result<T>, finished: Result<(), CodecError>) -> Result<T> {
    if loaded.as_ref().err().is_some_and(is_resource_limit) {
        return loaded;
    }
    if let Err(error @ CodecError::ResourceLimit(_)) = finished {
        return Err(error.into());
    }
    loaded
}

fn is_resource_limit(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<CodecError>(),
        Some(CodecError::ResourceLimit(_))
    )
}

fn lift(error: CodecError, context: &str) -> anyhow::Error {
    match error {
        error @ CodecError::ResourceLimit(_) => anyhow::Error::from(error),
        error => anyhow::Error::from(error).context(context.to_owned()),
    }
}

fn lift_member(error: CodecError, kind: &str, name: &str) -> anyhow::Error {
    match error {
        error @ CodecError::ResourceLimit(_) => anyhow::Error::from(error),
        error => {
            anyhow::Error::from(error).context(format!("opening {kind} {}", shell_quote(name)))
        }
    }
}

fn partition(
    kind: ContainerKind,
    left: &BTreeMap<String, Member<'_>>,
    right: &BTreeMap<String, Member<'_>>,
    gap: u64,
    max_runs: CountLimit,
) -> Comparison {
    let mut unchanged_count = 0usize;
    let mut removed = Vec::new();
    let mut changed = Vec::new();
    for (name, member) in left {
        match right.get(name) {
            None => removed.push(side(name, member)),
            Some(other) => {
                let summary = match (member.bytes, other.bytes) {
                    (Some(left_bytes), Some(right_bytes)) => {
                        diff::compare(left_bytes, right_bytes, gap, max_runs)
                    }
                    _ => diff::compare(&[], &[], gap, max_runs),
                };
                if summary.identical() && member.kind == other.kind {
                    unchanged_count += 1;
                } else {
                    changed.push(changed_member(name, member, other, &summary));
                }
            }
        }
    }
    let mut added = Vec::new();
    for (name, member) in right {
        if !left.contains_key(name) {
            added.push(side(name, member));
        }
    }
    Comparison {
        container_kind: kind.label(),
        identical: removed.is_empty() && added.is_empty() && changed.is_empty(),
        unchanged_count,
        gap,
        added,
        removed,
        changed,
    }
}

fn side(name: &str, member: &Member<'_>) -> Side {
    Side {
        name: name.to_owned(),
        kind: member.kind,
        size: member.bytes.map(|bytes| u64_from_index(bytes.len())),
        sha256: member.bytes.map(sha256_hex),
    }
}

fn changed_member(
    name: &str,
    left: &Member<'_>,
    right: &Member<'_>,
    summary: &DiffSummary,
) -> Changed {
    let runs = summary
        .runs()
        .iter()
        .map(|run| Run {
            start: run.start(),
            len: run.len().get(),
        })
        .collect::<Vec<_>>();
    let total_runs = summary.run_count;
    let runs_truncated = runs.len() < total_runs;
    Changed {
        name: name.to_owned(),
        kind_a: left.kind,
        kind_b: right.kind,
        size_a: left.bytes.map(|bytes| u64_from_index(bytes.len())),
        size_b: right.bytes.map(|bytes| u64_from_index(bytes.len())),
        sha256_a: left.bytes.map(sha256_hex),
        sha256_b: right.bytes.map(sha256_hex),
        differing_bytes: summary.differing(),
        first_diff: summary.first(),
        runs,
        runs_truncated,
        total_runs,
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

    use super::{compare, render, render_json, Comparison};

    fn limits() -> ResourceLimits {
        ResourceLimits::desktop()
    }

    fn compare_ok(a: &[u8], b: &[u8], gap: u64, max_runs: Option<NonZeroUsize>) -> Comparison {
        compare(a, b, limits(), gap, max_runs).expect("containers compare")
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
        let text = render(&comparison, Path::new("a.zip"), Path::new("b.zip"));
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
        assert_eq!(comparison.added[0].name, "next.txt");
        assert_eq!(comparison.added[0].size, Some(4));
        assert_eq!(
            comparison.added[0].sha256.as_deref(),
            Some(sha256_hex(b"next").as_str())
        );
        assert_eq!(comparison.removed.len(), 1);
        assert_eq!(comparison.removed[0].name, "gone.txt");
        assert_eq!(
            comparison.removed[0].sha256.as_deref(),
            Some(sha256_hex(b"gone").as_str())
        );
        assert_eq!(comparison.changed.len(), 1);
        let changed = &comparison.changed[0];
        assert_eq!(changed.name, "change.txt");
        assert_eq!(changed.differing_bytes, 2);
        assert_eq!(changed.first_diff, Some(1));
        assert_eq!(changed.total_runs, 1);
        assert!(!changed.runs_truncated);
        assert_eq!(changed.runs.len(), 1);
        assert_eq!((changed.runs[0].start, changed.runs[0].len), (1, 3));
        let text = render(&comparison, Path::new("a.zip"), Path::new("b.zip"));
        assert!(text.contains("verdict: differ"));
        assert!(text.contains("  'next.txt'  entry  size 4  sha256"));
        assert!(text.contains("  'gone.txt'  entry  size 4  sha256"));
        assert!(text.contains("changed (gap 1):"));
        assert!(text.contains("first 0x00000001"));
        assert!(text.contains("    [0x00000001..0x00000004)"));
    }

    #[test]
    fn length_only_member_change_has_no_first_diff() {
        let left = zip_of(&[stored("body.txt", b"hello", 2001)]);
        let right = zip_of(&[stored("body.txt", b"hello!!", 2001)]);
        let comparison = compare_ok(&left, &right, 0, None);
        assert!(!comparison.is_identical());
        let changed = &comparison.changed[0];
        assert_eq!((changed.size_a, changed.size_b), (Some(5), Some(7)));
        assert_eq!(changed.differing_bytes, 0);
        assert_eq!(changed.first_diff, None);
        assert!(changed.runs.is_empty());
        assert_eq!(changed.total_runs, 0);
        assert!(!changed.runs_truncated);
        let text = render(&comparison, Path::new("a.zip"), Path::new("b.zip"));
        assert!(text.contains("size 5 -> 7  differ 0  first none"));
    }

    #[test]
    fn max_runs_truncates_member_runs() {
        let left = zip_of(&[stored("body.bin", b"abcdefg", 2001)]);
        let right = zip_of(&[stored("body.bin", b"XbXdXfg", 2001)]);
        let comparison = compare_ok(&left, &right, 0, NonZeroUsize::new(1));
        let changed = &comparison.changed[0];
        assert_eq!(changed.differing_bytes, 3);
        assert_eq!(changed.first_diff, Some(0));
        assert_eq!(changed.total_runs, 3);
        assert!(changed.runs_truncated);
        assert_eq!(changed.runs.len(), 1);
        assert_eq!((changed.runs[0].start, changed.runs[0].len), (0, 1));
        let text = render(&comparison, Path::new("a.zip"), Path::new("b.zip"));
        assert!(text.contains("    … 2 more runs (raise --max-runs)"));
        let value: serde_json::Value =
            serde_json::from_str(&render_json(&comparison).expect("json")).expect("parse");
        assert_eq!(value["command"], "inspect");
        assert_eq!(value["subcommand"], "cmp-container");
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
        assert_eq!(value["changed"][0]["first_diff"], 0);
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
        let error = compare(&duplicated, &single, limits(), 0, None).expect_err("duplicate names");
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
        assert_eq!(member.name, "Payload");
        assert_eq!(member.kind_a.label(), "stream");
        assert_eq!((member.size_a, member.size_b), (Some(4096), Some(4096)));
        assert_eq!(member.differing_bytes, 1);
        assert_eq!(member.first_diff, Some(0));
        assert_eq!((member.runs[0].start, member.runs[0].len), (0, 1));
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
        assert_eq!(comparison.added[0].name, "Notes");
        assert_eq!(comparison.added[0].kind.label(), "storage");
        assert_eq!(comparison.added[0].size, None);
        assert_eq!(comparison.added[0].sha256, None);
        let text = render(&comparison, Path::new("a.cfb"), Path::new("b.cfb"));
        assert!(text.contains("  'Notes'  storage\n"), "{text}");
        let json: serde_json::Value =
            serde_json::from_str(&render_json(&comparison).expect("json")).expect("parse");
        assert!(json["added"][0]["size_b"].is_null());
        assert!(json["added"][0]["sha256_b"].is_null());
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
        assert_eq!(changed.name, "Notes");
        assert_eq!(
            (changed.kind_a.label(), changed.kind_b.label()),
            ("storage", "stream")
        );
        assert_eq!((changed.size_a, changed.size_b), (None, Some(0)));
        assert_eq!(changed.sha256_a, None);
        assert_eq!(changed.sha256_b.as_deref(), Some(sha256_hex(&[]).as_str()));
        assert_eq!(changed.differing_bytes, 0);
        assert_eq!(changed.first_diff, None);
        let text = render(&comparison, Path::new("a.cfb"), Path::new("b.cfb"));
        assert!(
            text.contains("  'Notes'  storage -> stream  size - -> 0  differ 0  first none"),
            "{text}"
        );
    }

    #[test]
    fn truncated_zip_prefix_is_rejected_not_identical() {
        let error = compare(b"PK\x03\x04", &zip_of(&[]), limits(), 8, None)
            .expect_err("truncated ZIP must not compare as valid empty archive");
        let message = format!("{error:#}");
        assert!(message.contains("ZIP central directory"), "{message}");
    }

    #[test]
    fn zip_and_cfb_cannot_be_compared() {
        let error = compare(&zip_of(&[]), &compound_fixture(), limits(), 8, None)
            .expect_err("different container kinds");
        let message = format!("{error:#}");
        assert!(
            message.contains("cannot compare a zip container with a cfb container"),
            "{message}"
        );
        let reversed = compare(&compound_fixture(), &zip_of(&[]), limits(), 8, None)
            .expect_err("different container kinds");
        assert!(
            format!("{reversed:#}").contains("cannot compare a zip container with a cfb container")
        );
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
