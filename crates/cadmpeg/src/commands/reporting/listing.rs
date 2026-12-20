// SPDX-License-Identifier: Apache-2.0
//! Bounded terminal listings of loss notes and check findings.
//!
//! One report can hold millions of record ids. A terminal listing prints,
//! for each kind of note, its first note with the message cut to a few list
//! items, counts the notes and kinds it leaves out, and says where every note
//! is whole. The JSON report keeps every note whole.

use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use cadmpeg_ir::report::Severity;

use crate::application::artifact_store::ReportDestination;

/// The kinds of note one section lists before it counts the rest.
const KINDS_LISTED: usize = 12;
/// The notes of one kind a section lists before it counts the rest.
const NOTES_LISTED: usize = 1;
/// The length past which a message that ends with a list keeps only the
/// start of the list, in bytes.
const LIST_BYTES: usize = 240;
/// The list items a shortened message keeps.
const ITEMS_KEPT: usize = 3;
/// The longest message a listing prints whole, in bytes.
const MESSAGE_BYTES: usize = 960;

/// Whether the terminal lists each kind of note and each entity count, as
/// `--verbose` asks.
static VERBOSE: AtomicBool = AtomicBool::new(false);

/// Lists each kind of note and each entity count on the terminal when
/// `verbose` is set. Otherwise one summary line stands for each listing.
pub(crate) fn set_verbose(verbose: bool) {
    VERBOSE.store(verbose, Ordering::Relaxed);
}

/// Whether the terminal lists each kind of note and each entity count.
pub(super) fn verbose() -> bool {
    VERBOSE.load(Ordering::Relaxed)
}

/// Write one line that counts `severities` by severity, most severe first.
pub(super) fn write_summary(
    writer: &mut impl Write,
    heading: &str,
    severities: impl IntoIterator<Item = Severity>,
) -> io::Result<()> {
    let mut counts: BTreeMap<std::cmp::Reverse<Severity>, usize> = BTreeMap::new();
    for severity in severities {
        *counts.entry(std::cmp::Reverse(severity)).or_default() += 1;
    }
    if counts.is_empty() {
        return Ok(());
    }
    let total: usize = counts.values().sum();
    let counts = counts
        .iter()
        .map(|(severity, count)| format!("{count} {}", severity.0))
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(
        writer,
        "{heading}: {total} ({counts}); --verbose lists them"
    )
}

/// Where a command writes every note whole: the `--report` file, when it
/// writes one.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FullReport<'a>(Option<&'a Path>);

impl<'a> FullReport<'a> {
    pub(crate) fn of(report: Option<&'a ReportDestination>) -> Self {
        Self(report.map(|report| match report {
            ReportDestination::File(file) => file.path.as_path(),
            ReportDestination::Stdout => Path::new("-"),
        }))
    }
}

impl fmt::Display for FullReport<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(path) => write!(f, "{} holds every note whole", path.display()),
            None => f.write_str("`--report FILE` writes every note whole"),
        }
    }
}

/// One note of a listing.
pub(super) struct Entry<'a> {
    pub(super) severity: Severity,
    /// The text before the message, which every note of one kind shares.
    pub(super) label: String,
    pub(super) message: &'a str,
    /// The entity to name after a finding.
    pub(super) entity: Option<&'a str>,
}

/// Write `entries` grouped by label, most severe kind first and otherwise in
/// report order. Returns whether the listing left anything out.
pub(super) fn write_entries<'a>(
    writer: &mut impl Write,
    entries: impl IntoIterator<Item = Entry<'a>>,
    noun: &str,
) -> io::Result<bool> {
    struct Kind<'a> {
        examples: Vec<Entry<'a>>,
        count: usize,
    }
    let mut kinds: Vec<Kind<'a>> = Vec::new();
    let mut position: BTreeMap<String, usize> = BTreeMap::new();
    for entry in entries {
        if let Some(&index) = position.get(&entry.label) {
            let kind = &mut kinds[index];
            kind.count += 1;
            if kind.examples.len() <= NOTES_LISTED {
                kind.examples.push(entry);
            }
        } else {
            position.insert(entry.label.clone(), kinds.len());
            kinds.push(Kind {
                examples: vec![entry],
                count: 1,
            });
        }
    }
    kinds.sort_by_key(|kind| std::cmp::Reverse(kind.examples[0].severity));
    let listed = if kinds.len() > KINDS_LISTED + 1 {
        KINDS_LISTED
    } else {
        kinds.len()
    };
    let mut shortened = listed < kinds.len();
    for kind in &kinds[..listed] {
        let shown = if kind.count > NOTES_LISTED + 1 {
            NOTES_LISTED
        } else {
            kind.count
        };
        for entry in &kind.examples[..shown] {
            shortened |= write_entry(writer, entry)?;
        }
        if shown < kind.count {
            shortened = true;
            writeln!(
                writer,
                "  {}: {} more {noun}(s) of this kind",
                kind.examples[0].label,
                kind.count - shown
            )?;
        }
    }
    let rest = &kinds[listed..];
    if !rest.is_empty() {
        let mut counts: BTreeMap<std::cmp::Reverse<Severity>, usize> = BTreeMap::new();
        for kind in rest {
            *counts
                .entry(std::cmp::Reverse(kind.examples[0].severity))
                .or_default() += kind.count;
        }
        let counts = counts
            .iter()
            .map(|(severity, count)| format!("{count} {}", severity.0))
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(writer, "  {} more kind(s) of {noun}: {counts}", rest.len())?;
    }
    Ok(shortened)
}

/// Write one entry, its message shortened. Returns whether it was shortened.
fn write_entry(writer: &mut impl Write, entry: &Entry<'_>) -> io::Result<bool> {
    let (message, cut) = bounded(entry.message);
    write!(writer, "  {}: {message}", entry.label)?;
    if cut {
        write!(writer, " …")?;
    }
    match entry.entity {
        Some(entity) => writeln!(writer, " ({entity})")?,
        None => writeln!(writer)?,
    }
    Ok(cut)
}

/// Write a free-form note line, its text shortened. Returns whether it was
/// shortened.
pub(super) fn write_note(writer: &mut impl Write, note: &str) -> io::Result<bool> {
    let (note, cut) = bounded(note);
    writeln!(writer, "  note: {note}{}", if cut { " …" } else { "" })?;
    Ok(cut)
}

/// Write the line that says where the whole report is.
pub(super) fn write_full_report(writer: &mut impl Write, full: FullReport<'_>) -> io::Result<()> {
    writeln!(writer, "  (shortened; {full})")
}

/// `message`, or its start, and whether it was cut.
///
/// A message longer than [`LIST_BYTES`] that has a list after its first
/// `": "` keeps [`ITEMS_KEPT`] items of the list. Any other message longer
/// than [`MESSAGE_BYTES`] is cut at its last space before that length.
fn bounded(message: &str) -> (&str, bool) {
    if message.len() <= LIST_BYTES {
        return (message, false);
    }
    let after_items = message
        .find(": ")
        .filter(|&start| start < LIST_BYTES)
        .and_then(|start| {
            let list = start + 2;
            message[list..]
                .match_indices(", ")
                .nth(ITEMS_KEPT - 1)
                .map(|(at, _)| list + at)
        })
        .filter(|&cut| cut <= MESSAGE_BYTES);
    if let Some(cut) = after_items {
        return (&message[..cut], true);
    }
    if message.len() <= MESSAGE_BYTES {
        return (message, false);
    }
    let mut end = MESSAGE_BYTES;
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    let cut = message[..end]
        .rfind(' ')
        .filter(|&at| at > 0)
        .unwrap_or(end);
    (&message[..cut], true)
}

/// `lines` with each repeated line written once, followed by how many times it
/// occurs.
pub(super) fn collapse_repeats(lines: Vec<String>) -> Vec<String> {
    let mut seen: Vec<(String, usize)> = Vec::new();
    let mut position: BTreeMap<String, usize> = BTreeMap::new();
    for line in lines {
        match position.get(&line) {
            Some(&at) => seen[at].1 += 1,
            None => {
                position.insert(line.clone(), seen.len());
                seen.push((line, 1));
            }
        }
    }
    seen.into_iter()
        .map(|(line, count)| {
            if count == 1 {
                line
            } else {
                format!("{line} (×{count})")
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
