// SPDX-License-Identifier: Apache-2.0
//! The naming report of a geometric container (`catia.md` §7.7): the result of
//! each feature, and the member that names each face, edge, and vertex.

use std::borrow::Cow;
use std::collections::HashMap;

use cadmpeg_core::decode::View;

use crate::container::FinjplSegment;
use crate::layout::naming_report_result_body as result_body;
use crate::layout::naming_report_row as row;
use crate::layout::token;

/// The versions whose rows the reader knows.
const VERSIONS: std::ops::RangeInclusive<u16> = 7..=16;
const RESULT_ROW: u16 = 2;
const MEMBER_ROW: u16 = 3;
/// The kind of the entity of a result, and of a tag entry with a tag.
const ONE_WORD: u16 = 4;

/// One naming report.
#[derive(Debug, PartialEq)]
pub(crate) struct NamingReport {
    /// The results in stored order.
    pub(crate) results: Vec<ReportResult>,
    pub(crate) members: HashMap<u32, ReportMember>,
}

/// The cells of one feature result.
#[derive(Debug, PartialEq)]
pub(crate) struct ReportResult {
    pub(crate) id: u32,
    /// The entity of the record that has the result.
    pub(crate) entity: u32,
    pub(crate) members: Vec<u32>,
    /// The results that the feature reads.
    pub(crate) sources: Vec<u32>,
    /// The names of the kernel body groups of the result (§7.7).
    pub(crate) tags: Vec<u32>,
}

/// One named cell.
#[derive(Debug, PartialEq)]
pub(crate) struct ReportMember {
    /// The result that names the cell.
    pub(crate) result: u32,
    pub(crate) key: ReportKey,
    /// The members that the cell derives from.
    pub(crate) sources: Vec<u32>,
    /// The tags of the cell's kernel objects.
    pub(crate) tags: Vec<u32>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum ReportKey {
    None,
    Text(String),
    Integer(u32),
    /// A list of integers.
    Numbers(Vec<u32>),
}

impl ReportKey {
    /// The key whose value has the octets `stored`: none, one integer, a
    /// counted text, or counted integers.
    pub(crate) fn read(stored: &[u8]) -> Option<Self> {
        if stored.is_empty() {
            return Some(Self::None);
        }
        let mut value = View::over_retained(stored);
        let count = value.u32_le()?;
        if value.is_empty() {
            return Some(Self::Integer(count));
        }
        let len = usize::try_from(count).ok()?;
        if value.remaining() == len {
            let text = std::str::from_utf8(value.unread()).ok()?;
            return Some(Self::Text(text.to_owned()));
        }
        (Some(value.remaining()) == len.checked_mul(4))
            .then(|| words(&mut value, count))
            .flatten()
            .map(Self::Numbers)
    }

    /// The key as a label has it. `None` for a list of integers, which no
    /// label has.
    pub(crate) fn text(&self) -> Option<Cow<'_, str>> {
        Some(match self {
            Self::None => Cow::Borrowed(""),
            Self::Text(key) => Cow::Borrowed(key),
            Self::Integer(key) => Cow::Owned(format!("*{key:X}")),
            Self::Numbers(_) => return None,
        })
    }
}

/// The reports that the segments of a file store.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct NamingReports {
    pub(crate) read: Vec<NamingReport>,
    /// The number of segments that open like a report and have no reading.
    pub(crate) unread: usize,
}

/// The reports of `segments`. A report follows the property table that opens
/// its segment.
pub(crate) fn read(data: &[u8], segments: &[FinjplSegment]) -> NamingReports {
    let mut reports = NamingReports::default();
    for segment in segments {
        let Some(stored) = after_table(data, segment) else {
            continue;
        };
        match report(View::over_retained(stored)) {
            Some(report) => reports.read.push(report),
            None if opens(View::over_retained(stored)) => reports.unread += 1,
            None => {}
        }
    }
    reports
}

/// The bytes of `segment` after its property table.
fn after_table<'a>(data: &'a [u8], segment: &FinjplSegment) -> Option<&'a [u8]> {
    let table = usize::try_from(segment.type_word).ok()?;
    let start = segment
        .range
        .start
        .checked_add(token::NAMED_STREAM_BLOCK.len())?
        .checked_add(table)?;
    data.get(start..segment.range.end)
}

/// The version and the result count that open `view`.
fn opening(view: &mut View<'_>) -> Option<(u16, u32)> {
    let version = view.u16_le()?;
    (view.u8()? == 1).then_some(())?;
    view.skip(4)?;
    if version >= 16 {
        view.skip(4)?;
    }
    Some((version, view.u32_le()?))
}

/// Whether `view` opens like a report of any version: a first result row
/// follows the count.
fn opens(mut view: View<'_>) -> bool {
    opening(&mut view).is_some_and(|(_, count)| count != 0)
        && view
            .take(row::LEN)
            .is_some_and(|head| View::u16_le_at(head, row::KIND) == Some(RESULT_ROW))
}

/// The report that opens `view`. `None` where a row does not close at its
/// stored length.
fn report(mut view: View<'_>) -> Option<NamingReport> {
    let (version, count) = opening(&mut view)?;
    VERSIONS.contains(&version).then_some(())?;
    view.counted(u64::from(count), row::LEN)?;
    let mut results = Vec::new();
    for _ in 0..count {
        results.push(result(&mut view, version)?);
    }
    let count = view.u32_le()?;
    view.counted(u64::from(count), row::LEN)?;
    let mut members = HashMap::new();
    for _ in 0..count {
        let (id, member) = member(&mut view, version)?;
        members.insert(id, member).is_none().then_some(())?;
    }
    Some(NamingReport { results, members })
}

/// The identity and the body of the next row of kind `kind`.
fn next_row<'a>(view: &mut View<'a>, kind: u16) -> Option<(u32, View<'a>)> {
    let head = view.take(row::LEN)?;
    (View::u16_le_at(head, row::KIND)? == kind).then_some(())?;
    let length = usize::try_from(View::u32_le_at(head, row::BODY_LENGTH)?).ok()?;
    let body = View::over_retained(view.take(length)?);
    Some((View::u32_le_at(head, row::ID)?, body))
}

fn result(view: &mut View<'_>, version: u16) -> Option<ReportResult> {
    let (id, mut body) = next_row(view, RESULT_ROW)?;
    let head = body.take(result_body::LEN)?;
    (View::u16_le_at(head, result_body::ENTITY_KIND)? == ONE_WORD).then_some(())?;
    let entity = View::u32_le_at(head, result_body::ENTITY)?;
    if version >= 10 {
        body.skip(1)?;
    }
    let count = if version < 11 {
        u32::from(body.u16_le()?)
    } else {
        body.u32_le()?
    };
    let members = words(&mut body, count)?;
    extras(&mut body, version)?;
    let tags = tags(&mut body)?;
    let sources = if version >= 12 {
        short_list(&mut body)?
    } else {
        Vec::new()
    };
    if version >= 13 {
        body.skip(4)?;
    }
    body.is_empty().then_some(ReportResult {
        id,
        entity,
        members,
        sources,
        tags,
    })
}

fn member(view: &mut View<'_>, version: u16) -> Option<(u32, ReportMember)> {
    let (id, mut body) = next_row(view, MEMBER_ROW)?;
    let result = body.u32_le()?;
    let sources = short_list(&mut body)?;
    body.skip(1)?;
    let name = key(&mut body)?;
    key(&mut body)?;
    body.skip(match version {
        ..10 => 0,
        10..15 => 1,
        15.. => 2,
    })?;
    extras(&mut body, version)?;
    let tags = tags(&mut body)?;
    // The versions before 11 store the last byte or none.
    let last = usize::from(version > 10);
    (last..=1).contains(&body.remaining()).then_some((
        id,
        ReportMember {
            result,
            key: name,
            sources,
            tags,
        },
    ))
}

fn words(view: &mut View<'_>, count: u32) -> Option<Vec<u32>> {
    view.counted(u64::from(count), 4)?;
    (0..count).map(|_| view.u32_le()).collect()
}

/// A list with a two-byte count.
fn short_list(view: &mut View<'_>) -> Option<Vec<u32>> {
    let count = view.u16_le()?;
    words(view, u32::from(count))
}

/// The extra words of a row. A version before 10 has none.
fn extras(view: &mut View<'_>, version: u16) -> Option<()> {
    if version >= 10 {
        short_list(view)?;
    }
    Some(())
}

/// The value of a two-byte length, which is zero where there is none.
fn key(view: &mut View<'_>) -> Option<ReportKey> {
    let length = view.u16_le()?;
    ReportKey::read(view.take(usize::from(length))?)
}

fn tags(view: &mut View<'_>) -> Option<Vec<u32>> {
    let count = view.u16_le()?;
    let mut tags = Vec::new();
    for _ in 0..count {
        match view.u16_le()? {
            0 => {}
            ONE_WORD => tags.push(view.u32_le()?),
            _ => return None,
        }
    }
    Some(tags)
}

#[cfg(test)]
mod tests;
