// SPDX-License-Identifier: Apache-2.0
//! Bounded terminal listings of loss notes and check findings.
//!
//! One report can hold millions of record ids. A terminal listing prints,
//! for each kind of note, its first note with the message cut to a few list
//! items, counts the notes and kinds it leaves out, and says where every note
//! is whole. The JSON report keeps every note whole.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Write};
use std::path::Path;

use cadmpeg_ir::report::Severity;

use crate::application::artifact_store::ReportDestination;

const KINDS_LISTED: usize = 12;
const KINDS_THRESHOLD: usize = KINDS_LISTED + 1;
const NOTES_LISTED: usize = 1;
const NOTES_THRESHOLD: usize = NOTES_LISTED + 1;
const LIST_BYTES: usize = 240;
const ITEMS_KEPT: usize = 3;
const ITEMS_LAST: usize = ITEMS_KEPT - 1;
const MESSAGE_BYTES: usize = 960;

fn severity_counts(items: impl IntoIterator<Item = (Severity, usize)>) -> Option<(usize, String)> {
    let mut counts: BTreeMap<std::cmp::Reverse<Severity>, usize> = BTreeMap::new();
    for (severity, count) in items {
        let slot = counts.entry(std::cmp::Reverse(severity)).or_default();
        *slot = slot.checked_add(count)?;
    }
    if counts.is_empty() {
        return None;
    }
    let total = counts
        .values()
        .copied()
        .try_fold(0_usize, usize::checked_add)?;
    let formatted = counts
        .iter()
        .map(|(severity, count)| format!("{count} {}", severity.0))
        .collect::<Vec<_>>()
        .join(", ");
    Some((total, formatted))
}

pub(super) fn write_summary(
    writer: &mut impl Write,
    heading: &str,
    severities: impl IntoIterator<Item = Severity>,
) -> io::Result<()> {
    let Some((total, counts)) = severity_counts(severities.into_iter().map(|s| (s, 1))) else {
        return Ok(());
    };
    writeln!(
        writer,
        "{heading}: {total} ({counts}); --verbose lists them"
    )
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FullReport<'a> {
    path: Option<&'a Path>,
    verbose: bool,
}

impl<'a> FullReport<'a> {
    pub(crate) fn of(report: Option<&'a ReportDestination>, verbose: bool) -> Self {
        Self {
            path: report.map(|report| match report {
                ReportDestination::File(file) => file.path.as_path(),
                ReportDestination::Stdout => Path::new("-"),
            }),
            verbose,
        }
    }

    pub(crate) const fn verbose(self) -> bool {
        self.verbose
    }
}

impl fmt::Display for FullReport<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.path {
            Some(path) => write!(f, "{} holds every note whole", path.display()),
            None => f.write_str("`--report FILE` writes every note whole"),
        }
    }
}

pub(super) struct Entry<'a> {
    pub(super) severity: Severity,
    pub(super) label: String,
    pub(super) message: &'a str,
    pub(super) entity: Option<&'a str>,
}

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
            kind.count = kind.count.checked_add(1_usize).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "entry count overflow")
            })?;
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
    let listed = if kinds.len() > KINDS_THRESHOLD {
        KINDS_LISTED
    } else {
        kinds.len()
    };
    let mut shortened = listed < kinds.len();
    for kind in &kinds[..listed] {
        let shown = if kind.count > NOTES_THRESHOLD {
            NOTES_LISTED
        } else {
            kind.count
        };
        for entry in &kind.examples[..shown] {
            shortened |= write_entry(writer, entry)?;
        }
        if shown < kind.count {
            shortened = true;
            let omitted = kind.count.checked_sub(shown).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "entry count underflow")
            })?;
            writeln!(
                writer,
                "  {}: {} more {noun}(s) of this kind",
                kind.examples[0].label, omitted
            )?;
        }
    }
    let rest = &kinds[listed..];
    if let Some((_, counts)) = severity_counts(
        rest.iter()
            .map(|kind| (kind.examples[0].severity, kind.count)),
    ) {
        writeln!(writer, "  {} more kind(s) of {noun}: {counts}", rest.len())?;
    }
    Ok(shortened)
}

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

pub(super) fn write_note(writer: &mut impl Write, note: &str) -> io::Result<bool> {
    let (note, cut) = bounded(note);
    writeln!(writer, "  note: {note}{}", if cut { " …" } else { "" })?;
    Ok(cut)
}

pub(super) fn write_full_report(writer: &mut impl Write, full: FullReport<'_>) -> io::Result<()> {
    writeln!(writer, "  (shortened; {full})")
}

/// Where the text ends that introduces a list. The colon after a record id introduces a
/// sentence about that record.
fn list_start(message: &str) -> Option<usize> {
    let mut colons = message.match_indices(": ").map(|(at, _)| at);
    colons.find(|&at| {
        let word = message[..at].rsplit(' ').next();
        !word.is_some_and(|word| word.contains('#'))
    })
}

fn bounded(message: &str) -> (&str, bool) {
    if message.len() <= LIST_BYTES {
        return (message, false);
    }
    let after_items = list_start(message)
        .filter(|&start| start < LIST_BYTES)
        .and_then(|start| {
            let list = start.checked_add(2_usize)?;
            message[list..]
                .match_indices(", ")
                .nth(ITEMS_LAST)
                .and_then(|(at, _)| list.checked_add(at))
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
        let Some(prev) = end.checked_sub(1_usize) else {
            break;
        };
        end = prev;
    }
    let cut = message[..end]
        .rfind(' ')
        .filter(|&at| at > 0)
        .unwrap_or(end);
    (&message[..cut], true)
}

pub(super) fn collapse_repeats(lines: Vec<String>) -> Vec<String> {
    let mut seen: Vec<(String, usize)> = Vec::new();
    let mut position: BTreeMap<String, usize> = BTreeMap::new();
    for line in lines {
        match position.get(&line) {
            Some(&at) => {
                if let Some(next) = seen[at].1.checked_add(1_usize) {
                    seen[at].1 = next;
                }
            }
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
