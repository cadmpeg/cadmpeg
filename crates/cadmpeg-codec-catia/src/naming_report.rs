// SPDX-License-Identifier: Apache-2.0
//! The naming report of a geometric container (`catia.md` §7.7): the result of
//! each feature, and the member that names each face, edge, and vertex.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::collections::HashMap;

use cadmpeg_core::decode::View;

use crate::container::FinjplSegment;
use crate::layout::naming_report_result_body as result_body;
use crate::layout::naming_report_row as row;
use crate::layout::token;

const VERSIONS: std::ops::RangeInclusive<u16> = 7..=16;
const RESULT_ROW: u16 = 2;
const MEMBER_ROW: u16 = 3;
const ONE_WORD: u16 = 4;

#[derive(Debug, PartialEq)]
pub(crate) struct NamingReport {
    pub(crate) results: Vec<ReportResult>,
    pub(crate) members: HashMap<u32, ReportMember>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct ReportResult {
    pub(crate) id: u32,
    pub(crate) entity: u32,
    pub(crate) members: Vec<u32>,
    pub(crate) sources: Vec<u32>,
    /// The names of the kernel body groups of the result (§7.7).
    pub(crate) tags: Vec<u32>,
}

pub(crate) enum WalkEvent<T> {
    Open {
        value: T,
        parent: Option<usize>,
        index: usize,
    },
    Close {
        index: usize,
    },
}

/// Depth-first walk of a location tree with node and depth limits.
/// Updates `room` for each opened node and queued child even when the walk aborts.
pub(crate) fn walk_location<T, C>(
    root: u32,
    room: &mut usize,
    max_depth: usize,
    mut read: impl FnMut(u32) -> Option<(T, C)>,
    mut visit: impl FnMut(WalkEvent<T>) -> Option<()>,
) -> Option<()>
where
    C: IntoIterator<Item = Option<u32>>,
    C::IntoIter: DoubleEndedIterator + ExactSizeIterator,
{
    enum Step {
        Open(u32, Option<usize>),
        Close(usize),
    }
    *room = room.checked_sub(1)?;
    let mut count = 0usize;
    let mut depth = 0usize;
    let mut steps = vec![Step::Open(root, None)];
    while let Some(step) = steps.pop() {
        match step {
            Step::Open(id, parent) => {
                let (value, children) = read(id)?;
                let children = children.into_iter();
                *room = room.checked_sub(children.len())?;
                depth = depth.checked_add(1)?;
                (depth <= max_depth).then_some(())?;
                let index = count;
                count = count.checked_add(1)?;
                visit(WalkEvent::Open {
                    value,
                    parent,
                    index,
                })?;
                steps.push(Step::Close(index));
                for child in children.rev() {
                    steps.push(Step::Open(child?, Some(index)));
                }
            }
            Step::Close(index) => {
                depth = depth.checked_sub(1)?;
                visit(WalkEvent::Close { index })?;
            }
        }
    }
    Some(())
}

#[derive(Debug, PartialEq)]
pub(crate) struct ReportMember {
    pub(crate) result: u32,
    pub(crate) key: ReportKey,
    pub(crate) sources: Vec<u32>,
    pub(crate) tags: Vec<u32>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum ReportKey {
    None,
    Text(String),
    Integer(u32),
    Numbers,
}

impl ReportKey {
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
        (Some(value.remaining()) == len.checked_mul(4)).then_some(Self::Numbers)
    }

    pub(crate) fn text(&self) -> Option<Cow<'_, str>> {
        Some(match self {
            Self::None => Cow::Borrowed(""),
            Self::Text(key) => Cow::Borrowed(key),
            Self::Integer(key) => Cow::Owned(format!("*{key:X}")),
            Self::Numbers => return None,
        })
    }
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct NamingReports {
    pub(crate) read: Vec<NamingReport>,
    pub(crate) unread: usize,
}

pub(crate) fn read(data: &[u8], segments: &[FinjplSegment]) -> NamingReports {
    let mut reports = NamingReports::default();
    for segment in segments {
        let Some(stored) = after_table(data, segment) else {
            continue;
        };
        match report(View::over_retained(stored)) {
            Some(report) => reports.read.push(report),
            None if opens(View::over_retained(stored)) => {
                if let Some(next) = reports.unread.checked_add(1) {
                    reports.unread = next;
                }
            }
            None => {}
        }
    }
    reports
}

fn after_table<'a>(data: &'a [u8], segment: &FinjplSegment) -> Option<&'a [u8]> {
    let table = usize::try_from(segment.type_word).ok()?;
    let start = segment
        .range
        .start
        .checked_add(token::NAMED_STREAM_BLOCK.len())?
        .checked_add(table)?;
    data.get(start..segment.range.end)
}

fn opening(view: &mut View<'_>) -> Option<(u16, u32)> {
    let version = view.u16_le()?;
    (view.u8()? == 1).then_some(())?;
    view.skip(4)?;
    if version >= 16 {
        view.skip(4)?;
    }
    Some((version, view.u32_le()?))
}

fn opens(mut view: View<'_>) -> bool {
    opening(&mut view).is_some_and(|(_, count)| count != 0)
        && view
            .take(row::LEN)
            .is_some_and(|head| View::u16_le_at(head, row::KIND) == Some(RESULT_ROW))
}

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

fn short_list(view: &mut View<'_>) -> Option<Vec<u32>> {
    let count = view.u16_le()?;
    words(view, u32::from(count))
}

fn extras(view: &mut View<'_>, version: u16) -> Option<()> {
    if version >= 10 {
        short_list(view)?;
    }
    Some(())
}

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
