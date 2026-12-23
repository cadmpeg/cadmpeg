// SPDX-License-Identifier: Apache-2.0
//! Allocation-scoped sheet groups and their packed face rosters.

mod endpoint_sites;
pub(in crate::families::freeform) mod shown_wires;
mod witnesses;

use std::cell::RefCell;
use std::collections::{btree_map::Entry, BTreeMap, BTreeSet};
use std::rc::Rc;

use cadmpeg_core::decode::View;
use cadmpeg_ir::math::Point3;

use crate::wire::bytes::{allocation_reference, AllocationReference, AllocationReferenceEncoding};
use crate::wire::records::{
    parse_consolidated_allocation_record, ConsolidatedFamily as Family,
    ConsolidatedFrameFlag as Flag, ConsolidatedRecord, SourceExtent,
};

use super::roster::{
    allocation_width, legacy_body, logical_bytes, payload, roster_tail, sheet_references,
    sheet_references_with_flags, wide_roster, BodyRoots, Member, SheetMembers,
};
use super::trimmed_face::{RollingSupports, Source};
use super::{boundary, fit, CadIr, Patch, Stream};

fn identity_token(record: &ConsolidatedRecord) -> Option<usize> {
    if u8::from(record.width()) != 4 {
        return None;
    }
    let token = usize::try_from(record.header_token()).ok()?;
    (token != 0).then_some(token)
}

fn apply_signed_delta(address: usize, delta: i64) -> Option<usize> {
    if delta >= 0 {
        address.checked_add(usize::try_from(delta).ok()?)
    } else {
        address.checked_sub(usize::try_from(delta.unsigned_abs()).ok()?)
    }
}

pub(super) fn root(record: &ConsolidatedRecord, bytes: &[u8]) -> bool {
    root_with_header(record, bytes, allocation_width(record).is_some())
}

fn identity_root(record: &ConsolidatedRecord, bytes: &[u8]) -> bool {
    root_with_header(record, bytes, identity_token(record).is_some())
}

fn root_with_header(record: &ConsolidatedRecord, bytes: &[u8], header_ok: bool) -> bool {
    if record.family() != Family::B
        || record.flag() != Flag::Flag13
        || record.class() != 0x5b
        || !header_ok
    {
        return false;
    }
    let Some(body) = payload(bytes, record).filter(|p| shell_slots(p).is_some()) else {
        return false;
    };
    if u8::from(record.width()) == 1
        && record.header_token() == 5
        && body.ends_with(&[8, 0xd6, 0x28])
    {
        return true;
    }
    let Some(next) = record
        .range()
        .and_then(|r| parse_consolidated_allocation_record(bytes, r.end, bytes.len()))
    else {
        return false;
    };
    if next.class() == 0x65
        && next.flag() == Flag::Flag03
        && payload(bytes, &next).and_then(uncompressed_lump).is_some()
    {
        return true;
    }
    next.class() == 0x61
        && next.flag() == Flag::Flag03
        && payload(bytes, &next)
            .and_then(|p| {
                sheet_references_with_flags(p, next.family(), 3)
                    .or_else(|| sheet_references_with_flags(p, next.family(), 1))
            })
            .is_some()
}

pub(super) fn backward_root(record: &ConsolidatedRecord, bytes: &[u8]) -> bool {
    backward_root_with_header(record, bytes, allocation_width(record).is_some())
}

fn distant_root(record: &ConsolidatedRecord, bytes: &[u8]) -> bool {
    record.family() == Family::B
        && record.flag() == Flag::Flag13
        && record.class() == 0x5b
        && allocation_width(record).is_some()
        && payload(bytes, record)
            .and_then(|body| domain_slots(body, false))
            .is_some_and(|slots| matches!(slots.as_slice(), &[slot] if slot > 0))
}

pub(super) fn has_distant_sheet_root(bytes: &[u8], records: &[ConsolidatedRecord]) -> bool {
    let count = records.len();
    let widths = records.iter().map(allocation_width).collect::<Vec<_>>();
    let mut seg_id = Vec::with_capacity(count);
    let mut prefix_after = Vec::with_capacity(count);
    let mut seg_start = Vec::new();
    let mut seg_end = Vec::new();
    let mut cur_sum = 0_usize;
    let mut in_seg = false;
    for (index, width) in widths.iter().copied().enumerate() {
        let Some(width) = width else {
            if in_seg {
                seg_end.push(index);
                in_seg = false;
            }
            seg_id.push(usize::MAX);
            prefix_after.push(0);
            continue;
        };
        let same_seg = in_seg
            && crate::wire::records::records_are_contiguous(&records[index - 1..=index])
            && cur_sum.checked_add(width).is_some();
        if !same_seg {
            if in_seg {
                seg_end.push(index);
            }
            seg_start.push(index);
            cur_sum = 0;
            in_seg = true;
        }
        cur_sum += width;
        seg_id.push(seg_start.len() - 1);
        prefix_after.push(cur_sum);
    }
    if in_seg {
        seg_end.push(count);
    }
    let forward_target = |origin: usize, value: usize| -> Option<usize> {
        let end = value.checked_add(1)?;
        let first = origin.checked_add(1)?;
        let first_width = (*widths.get(first)?)?;
        if !crate::wire::records::records_are_contiguous(&records[origin..=first]) {
            return None;
        }
        let seg = seg_id[first];
        let base = prefix_after[first] - first_width;
        let offset = prefix_after[first..seg_end[seg]].partition_point(|&sum| sum - base <= end);
        (offset > 0).then_some(first + offset - 1)
    };
    let is_axis_group = |group_index: usize| {
        group_index
            .checked_sub(crate::families::b5::graph::AXIS_SYSTEM_CARRIERS.len())
            .is_some_and(|start| {
                records[start..group_index]
                    .iter()
                    .map(ConsolidatedRecord::class)
                    .eq(crate::families::b5::graph::AXIS_SYSTEM_CARRIERS)
            })
    };
    let resolve_face = |shell_index: usize, reference: AllocationReference| -> bool {
        let Ok(value) = usize::try_from(reference.value) else {
            return false;
        };
        let is_face = |frame: &ConsolidatedRecord| {
            frame.family() == Family::B && frame.class() == 0x5f && frame.flag() == Flag::Flag03
        };
        match reference.encoding {
            AllocationReferenceEncoding::BackwardDistance
            | AllocationReferenceEncoding::WidthCoded
                if value != 0 =>
            {
                if shell_index == 0
                    || widths[shell_index].is_none()
                    || !crate::wire::records::records_are_contiguous(
                        &records[shell_index - 1..=shell_index],
                    )
                {
                    return false;
                }
                let seg = seg_id[shell_index];
                let total = prefix_after[shell_index];
                if value == total {
                    let start = seg_start[seg];
                    return start > 0
                        && crate::wire::records::records_are_contiguous(
                            &records[start - 1..=start],
                        )
                        && is_face(&records[start - 1]);
                }
                let Some(want) = total.checked_sub(value) else {
                    return false;
                };
                let start = seg_start[seg];
                prefix_after[start..shell_index]
                    .binary_search(&want)
                    .ok()
                    .is_some_and(|offset| is_face(&records[start + offset]))
            }
            AllocationReferenceEncoding::OwnedChild
            | AllocationReferenceEncoding::TaggedU8
            | AllocationReferenceEncoding::TaggedU16
            | AllocationReferenceEncoding::TaggedU24 => {
                forward_target(shell_index, value).is_some_and(|index| is_face(&records[index]))
            }
            _ => false,
        }
    };
    for (group_index, record) in records.iter().enumerate() {
        if !distant_root(record, bytes) || is_axis_group(group_index) {
            continue;
        }
        let Some(slots) = payload(bytes, record).and_then(|body| domain_slots(body, false)) else {
            continue;
        };
        let &[slot] = slots.as_slice() else {
            continue;
        };
        let Some(target_index) = forward_target(group_index, slot) else {
            continue;
        };
        let target_frame = &records[target_index];
        let (shell_index, expected_flags) = if target_frame.family() == Family::B
            && target_frame.flag() == Flag::Flag03
            && target_frame.class() == 0x65
            && payload(bytes, target_frame) == Some(&[0x81, 0x03, 0x05, 0x0d])
        {
            let Some(lump) = records.get(target_index + 1) else {
                continue;
            };
            if target_index + 2 >= records.len()
                || !crate::wire::records::records_are_contiguous(
                    &records[target_index..=target_index + 2],
                )
                || lump.family() != Family::B
                || lump.flag() != Flag::Flag03
                || lump.class() != 0x60
                || payload(bytes, lump) != Some(&[0x81, 0x03])
            {
                continue;
            }
            (target_index + 2, Some(1_u8))
        } else {
            (target_index, None)
        };
        let shell_frame = &records[shell_index];
        if shell_frame.class() != 0x61 || shell_frame.flag() != Flag::Flag03 {
            continue;
        }
        let Some(body) = payload(bytes, shell_frame) else {
            continue;
        };
        let refs = match expected_flags {
            Some(flags) => sheet_references_with_flags(body, shell_frame.family(), flags),
            None => sheet_references(body, shell_frame.family()),
        };
        if let Some((references, _)) = refs {
            if !references.is_empty()
                && references
                    .into_iter()
                    .all(|reference| resolve_face(shell_index, reference))
            {
                return true;
            }
        }
    }
    false
}

fn identity_backward_root(record: &ConsolidatedRecord, bytes: &[u8]) -> bool {
    backward_root_with_header(record, bytes, identity_token(record).is_some())
}

fn backward_root_with_header(record: &ConsolidatedRecord, bytes: &[u8], header_ok: bool) -> bool {
    record.family() == Family::B
        && record.flag() == Flag::Flag13
        && record.class() == 0x5b
        && payload(bytes, record)
            .and_then(backward_shell_distance)
            .is_some()
        && header_ok
}

fn increasing_slots(
    bytes: &[u8],
    count: usize,
    at: &mut usize,
    require_zero_start: bool,
) -> Option<Vec<usize>> {
    if count == 0 || count > bytes.len().checked_sub(*at)? {
        return None;
    }
    let mut slots = Vec::new();
    for _ in 0..count {
        let reference = allocation_reference(bytes, at)?;
        if !matches!(
            reference.encoding,
            AllocationReferenceEncoding::OwnedChild
                | AllocationReferenceEncoding::TaggedU8
                | AllocationReferenceEncoding::TaggedU16
                | AllocationReferenceEncoding::TaggedU24
        ) {
            return None;
        }
        let slot = usize::try_from(reference.value).ok()?;
        if slots.last().is_some_and(|&previous| slot <= previous) {
            return None;
        }
        slots.push(slot);
    }
    (!require_zero_start || slots.first() == Some(&0)).then_some(slots)
}

fn shell_slots(bytes: &[u8]) -> Option<Vec<usize>> {
    domain_slots(bytes, true)
}

fn domain_slots(bytes: &[u8], require_zero_start: bool) -> Option<Vec<usize>> {
    let (count, mut at) = match *bytes.first()? {
        0x08 => (*bytes.get(1)?, 2),
        lead => (lead.checked_sub(0x80)?, 1),
    };
    let slots = increasing_slots(bytes, usize::from(count), &mut at, require_zero_start)?;
    group_trailer(bytes.get(at..)?, count)?;
    Some(slots)
}

fn is_uncompressed_group(bytes: &[u8]) -> bool {
    let Some((count, mut at)) = (match bytes.first().copied() {
        Some(0x08) => bytes.get(1).copied().map(|c| (c, 2)),
        Some(lead) => lead.checked_sub(0x80).map(|c| (c, 1)),
        None => None,
    }) else {
        return false;
    };
    if increasing_slots(bytes, usize::from(count), &mut at, true).is_none() {
        return false;
    }
    bytes
        .get(at..)
        .and_then(|tail| uncompressed_bounds_trailer(tail, count))
        .is_some()
}

fn uncompressed_bounds_trailer(bytes: &[u8], count: u8) -> Option<&[u8]> {
    let mut tail = View::over_retained(bytes);
    if tail.u32_le()? != u32::from(count) {
        return None;
    }
    match tail.u8()? {
        0 => {}
        1 => {
            for _ in 0..3 {
                let lo = tail.f32_le()?;
                let hi = tail.f32_le()?;
                if !lo.is_finite() || !hi.is_finite() || lo > hi {
                    return None;
                }
            }
        }
        _ => return None,
    }
    let writer_build = tail.take(2)?;
    (tail.remaining() == 0).then_some(writer_build)
}

fn uncompressed_lump(bytes: &[u8]) -> Option<Vec<AllocationReference>> {
    let (count, mut at) = match *bytes.first()? {
        0x08 => (usize::from(*bytes.get(1)?), 2),
        lead => (usize::from(lead.checked_sub(0x80)?), 1),
    };
    if count == 0 {
        return None;
    }
    let refs = (0..count)
        .map(|_| allocation_reference(bytes, &mut at))
        .collect::<Option<Vec<_>>>()?;
    let mut tail = View::over_retained(bytes.get(at..)?);
    if tail.u32_le()? != u32::try_from(count).ok()? || tail.take(2)? != [0x03, 0x00] {
        return None;
    }
    tail.is_empty().then_some(refs)
}

fn shell_container(bytes: &[u8]) -> Option<Vec<AllocationReference>> {
    let (count, mut at) = match *bytes.first()? {
        0x08 => (usize::from(*bytes.get(1)?), 2),
        lead => (usize::from(lead.checked_sub(0x80)?), 1),
    };
    if count == 0 {
        return None;
    }
    let refs = (0..count)
        .map(|_| allocation_reference(bytes, &mut at))
        .collect::<Option<Vec<_>>>()?;
    (at == bytes.len()).then_some(refs)
}

fn backward_shell_distance(bytes: &[u8]) -> Option<usize> {
    if *bytes.first()? != 0x81 {
        return None;
    }
    let mut at = 1;
    let reference = allocation_reference(bytes, &mut at)?;
    if !matches!(
        reference.encoding,
        AllocationReferenceEncoding::WidthCoded | AllocationReferenceEncoding::BackwardDistance
    ) {
        return None;
    }
    group_trailer(bytes.get(at..)?, 1)?;
    usize::try_from(reference.value)
        .ok()
        .filter(|&value| value != 0)
}

fn group_trailer(bytes: &[u8], count: u8) -> Option<&[u8]> {
    bounds_trailer(bytes, count).or_else(|| uncompressed_bounds_trailer(bytes, count))
}

fn bounds_trailer(bytes: &[u8], count: u8) -> Option<&[u8]> {
    let mut tail = View::over_retained(bytes);
    if tail.u8()? != count.checked_mul(4)?.checked_add(1)? || tail.u8()? != 1 {
        return None;
    }
    for _ in 0..3 {
        let lo = tail.f32_le()?;
        let hi = tail.f32_le()?;
        if !lo.is_finite() || !hi.is_finite() || lo > hi {
            return None;
        }
    }
    let trailer = tail.take(tail.remaining())?;
    (trailer == [1]
        || trailer == [3]
        || (trailer.len() == 2 && trailer[0] & 0x0f == 0x04)
        || (trailer.len() == 3 && trailer[0] == 8))
        .then_some(trailer)
}

fn roster(bytes: &[u8], family: Family) -> Option<(Vec<usize>, &[u8])> {
    let (count, mut at) = match (*bytes.first()?, family) {
        (0x18, Family::A) => return wide_roster(bytes, 3),
        (0x08, Family::A | Family::B) => (usize::from(*bytes.get(1)?), 2),
        (lead, _) => (usize::from(lead.checked_sub(0x80)?), 1),
    };
    let slots = increasing_slots(bytes, count, &mut at, false)?;
    let tail = bytes.get(at..)?;
    let bits = roster_tail(tail, count)?;
    let word_terminal = tail.ends_with(&[0xff, 0xff]) || tail.ends_with(&[0x00, 0x00]);
    (word_terminal || bits[0] & 0x0f == 3).then_some((slots, bits))
}

/// Whether a class-`61` sheet states a member before itself, or states slots
/// that the forward roster grammar does not admit.
fn names_member_ends(bytes: &[u8], family: Family) -> bool {
    sheet_references(bytes, family).is_some_and(|(references, _)| {
        references.iter().any(|reference| {
            matches!(
                reference.encoding,
                AllocationReferenceEncoding::BackwardDistance
                    | AllocationReferenceEncoding::WidthCoded
            )
        }) || roster(bytes, family).is_none()
    })
}

fn header_steps(frame: &ConsolidatedRecord, journal: Journal) -> bool {
    match journal {
        Journal::Compact => allocation_width(frame).is_some(),
        Journal::Signed => frame.token().allocation_delta().is_some(),
        Journal::Identity => identity_token(frame).is_some(),
    }
}

/// Each frame start of the journals of `source` in stream order, with the start
/// of the contiguous run that reaches it.
fn journal_runs(
    bytes: &[u8],
    records: &[ConsolidatedRecord],
    source: usize,
    journal: Journal,
) -> Vec<(usize, usize)> {
    let mut starts = records
        .iter()
        .filter(|record| record.source_index() == source)
        .map(|record| record.source_range().start);
    let mut runs = Vec::new();
    let mut next = starts.next();
    while let Some(start) = next {
        let mut position = start;
        runs.push((position, start));
        while let Some(frame) = parse_consolidated_allocation_record(bytes, position, bytes.len())
            .filter(|frame| header_steps(frame, journal))
        {
            position = frame.source_range().end;
            runs.push((position, start));
        }
        next = starts.find(|&candidate| candidate > position);
    }
    runs
}

/// The start of the run that reaches the frame at `seed`, or `seed` when no run
/// reaches it.
fn run_reaching(runs: &[(usize, usize)], seed: usize) -> usize {
    runs.binary_search_by_key(&seed, |&(position, _)| position)
        .map_or(seed, |index| runs[index].1)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Journal {
    Compact,
    Signed,
    Identity,
}

struct Allocations {
    starts: Vec<usize>,
    end_index: BTreeMap<usize, usize>,
    duplicate_ends: BTreeSet<usize>,
    records: Vec<ConsolidatedRecord>,
    limit: usize,
    journal: Journal,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct ReferenceReading {
    record: usize,
    value: u32,
    start: Option<usize>,
    end: Option<usize>,
}

struct GroupFaces {
    faces: Vec<(usize, usize, bool)>,
    containers: BTreeMap<usize, (usize, usize)>,
}

impl Allocations {
    #[cfg(test)]
    fn read(bytes: &[u8], start: usize, end: Option<usize>) -> Self {
        Self::read_journal(bytes, start, end, Journal::Compact)
    }

    fn read_journal(bytes: &[u8], start: usize, end: Option<usize>, journal: Journal) -> Self {
        let mut starts = Vec::new();
        let mut end_index = BTreeMap::new();
        let mut duplicate_ends = BTreeSet::new();
        let mut records = Vec::new();
        let mut position = start;
        let mut limit = 0usize;
        while let Some(frame) =
            parse_consolidated_allocation_record(bytes, position, end.unwrap_or(bytes.len()))
        {
            if end.is_none() && (root(&frame, bytes) || frame.class() == 0x65) {
                break;
            }
            let Some(next) = (match journal {
                Journal::Compact => {
                    allocation_width(&frame).and_then(|width| limit.checked_add(width))
                }
                Journal::Signed => frame
                    .token()
                    .allocation_delta()
                    .and_then(|delta| apply_signed_delta(limit, delta)),
                Journal::Identity => identity_token(&frame).filter(|&token| token > limit),
            }) else {
                break;
            };
            position = frame.source_range().end;
            starts.push(limit);
            if end_index.insert(next, records.len()).is_some() {
                duplicate_ends.insert(next);
            }
            records.push(frame);
            limit = next;
        }
        Self {
            starts,
            end_index,
            duplicate_ends,
            records,
            limit,
            journal,
        }
    }

    fn resolve(
        &self,
        index: usize,
        reference: AllocationReference,
        end_anchored: bool,
    ) -> Option<usize> {
        let value = usize::try_from(reference.value).ok()?;
        let slot = match reference.encoding {
            AllocationReferenceEncoding::OwnedChild
            | AllocationReferenceEncoding::TaggedU8
            | AllocationReferenceEncoding::TaggedU16
            | AllocationReferenceEncoding::TaggedU24 => self.after(index).checked_add(value)?,
            AllocationReferenceEncoding::BackwardDistance
            | AllocationReferenceEncoding::WidthCoded
                if value != 0 =>
            {
                return self.backward_target(index, value);
            }
            _ => return None,
        };
        if end_anchored {
            return self.ending_before(slot.checked_add(1)?);
        }
        self.starts.binary_search(&slot).ok()
    }

    fn resolve_or_end(
        &self,
        index: usize,
        reference: AllocationReference,
        end_anchored: bool,
    ) -> Option<usize> {
        self.resolve(index, reference, end_anchored)
            .or_else(|| (!end_anchored).then(|| self.resolve(index, reference, true))?)
    }

    fn supports_precede_group(
        &self,
        bytes: &[u8],
        group: &ConsolidatedRecord,
        members: &[(usize, usize, bool)],
    ) -> bool {
        !members.is_empty()
            && members.iter().all(|&(_, face, _)| {
                let support = (|| {
                    let bytes = payload(bytes, self.records.get(face)?)?;
                    let mut at = match bytes.first().copied()? {
                        0x08 => 2,
                        0x82..=0xff => 1,
                        _ => return None,
                    };
                    let reference = allocation_reference(bytes, &mut at)?;
                    let target = self.resolve_or_end(face, reference, false)?;
                    self.records.get(target)
                })();
                support
                    .is_some_and(|record| record.source_range().start < group.source_range().start)
            })
    }

    fn resolve_geometry(
        &self,
        index: usize,
        reference: AllocationReference,
        end_anchored: bool,
        prefer_ends: bool,
        readings: &RefCell<BTreeSet<ReferenceReading>>,
    ) -> Option<usize> {
        if !prefer_ends {
            return self.resolve_or_end(index, reference, end_anchored);
        }
        let start = self.resolve(index, reference, false);
        let end = self.resolve(index, reference, true);
        let selected = end.or(start)?;
        if start != end {
            readings.borrow_mut().insert(ReferenceReading {
                record: index,
                value: reference.value,
                start,
                end,
            });
        }
        Some(selected)
    }

    fn report_readings(
        &self,
        source: usize,
        readings: &RefCell<BTreeSet<ReferenceReading>>,
        refusal: &mut crate::nurbs::LaneRefusals,
    ) {
        for reading in readings.borrow().iter() {
            let offset = |index: usize| self.records[index].byte_offset();
            refusal.push_allocation_reference_reading(
                source,
                offset(reading.record),
                reading.value,
                reading.start.map(offset),
                reading.end.map(offset),
            );
        }
    }

    fn backward_target(&self, index: usize, distance: usize) -> Option<usize> {
        let end = self.after(index).checked_sub(distance)?;
        self.ending_before(end)
    }

    fn ending_before(&self, end: usize) -> Option<usize> {
        if self.duplicate_ends.contains(&end) {
            return None;
        }
        self.end_index.get(&end).copied()
    }

    fn after(&self, index: usize) -> usize {
        self.starts.get(index + 1).copied().unwrap_or(self.limit)
    }

    #[cfg(test)]
    fn faces(
        &self,
        bytes: &[u8],
        shells: &[usize],
        governing: bool,
    ) -> Option<Vec<(usize, usize, bool)>> {
        self.faces_and_containers_in_range(bytes, shells, 0, self.limit, governing)
            .map(|group| group.faces)
    }

    fn faces_and_containers_from_group(
        &self,
        bytes: &[u8],
        group: &ConsolidatedRecord,
        governing: bool,
    ) -> Option<GroupFaces> {
        let group_index = self
            .records
            .binary_search_by_key(&group.source_range().start, |r| r.source_range().start)
            .ok()?;
        let shells = payload(bytes, &self.records[group_index]).and_then(shell_slots)?;
        let base = self.after(group_index);
        let group_limit = self
            .records
            .iter()
            .enumerate()
            .skip(group_index + 1)
            .find(|(_, frame)| {
                (frame.family() == Family::B
                    && frame.flag() == Flag::Flag13
                    && frame.class() == 0x5b)
                    || (frame.class() == 0x65
                        && payload(bytes, frame) == Some(&[0x81, 0x03, 0x05, 0x0d]))
            })
            .map_or(self.limit, |(index, _)| self.starts[index]);
        self.faces_and_containers_in_range(bytes, &shells, base, group_limit, governing)
    }

    fn faces_and_containers_in_range(
        &self,
        bytes: &[u8],
        shells: &[usize],
        base: usize,
        group_limit: usize,
        governing: bool,
    ) -> Option<GroupFaces> {
        let mut output = Vec::new();
        let mut containers = BTreeMap::new();
        for (s, &rel_slot) in shells.iter().enumerate() {
            let slot = base.checked_add(rel_slot)?;
            let shell = self.starts.binary_search(&slot).ok()?;
            let frame = &self.records[shell];
            if frame.class() == 0x65 && frame.flag() == Flag::Flag03 {
                let lump_refs = uncompressed_lump(payload(bytes, frame)?)?;
                let mut seen = BTreeSet::new();
                for lump_ref in lump_refs {
                    let container = self.resolve(shell, lump_ref, false)?;
                    let cframe = &self.records[container];
                    if cframe.class() != 0x60 || cframe.flag() != Flag::Flag03 {
                        return None;
                    }
                    let shell_refs = shell_container(payload(bytes, cframe)?)?;
                    for (shell_order, shell_ref) in shell_refs.into_iter().enumerate() {
                        let roster_idx = self.resolve(container, shell_ref, false)?;
                        let rframe = &self.records[roster_idx];
                        if rframe.class() != 0x61 || rframe.flag() != Flag::Flag03 {
                            return None;
                        }
                        containers
                            .entry(roster_idx)
                            .or_insert((container, shell_order));
                        let rpayload = payload(bytes, rframe)?;
                        let (references, bits) =
                            sheet_references_with_flags(rpayload, rframe.family(), 1).or_else(
                                || sheet_references_with_flags(rpayload, rframe.family(), 3),
                            )?;
                        for (index, reference) in references.into_iter().enumerate() {
                            let face = self.resolve(roster_idx, reference, true)?;
                            let f = &self.records[face];
                            if f.class() != 0x5f
                                || f.family() != Family::B
                                || f.flag() != Flag::Flag03
                                || !seen.insert(face)
                            {
                                return None;
                            }
                            let bit = index + 4;
                            output.push((roster_idx, face, bits[bit / 8] & (1 << (bit % 8)) != 0));
                        }
                    }
                }
                continue;
            }
            if frame.class() != 0x61 || frame.flag() != Flag::Flag03 {
                return None;
            }
            let (members, bits) = roster(payload(bytes, frame)?, frame.family())?;
            let first = self.after(shell);
            let end = shells
                .get(s + 1)
                .and_then(|&next| base.checked_add(next))
                .unwrap_or(group_limit);
            let end_index = self.starts.partition_point(|&start| start < end);
            if !governing
                && self
                    .records
                    .get(shell + 1..end_index)?
                    .iter()
                    .filter(|f| f.class() == 0x5f)
                    .count()
                    != members.len()
            {
                return None;
            }
            for (index, member) in members.into_iter().enumerate() {
                let slot = first.checked_add(member)?;
                if slot >= end {
                    return None;
                }
                let face = self.starts.binary_search(&slot).ok()?;
                let f = &self.records[face];
                if f.class() != 0x5f
                    || f.family() != Family::B
                    || f.flag() != Flag::Flag03
                    || self.after(face).checked_sub(slot)? != 1
                {
                    return None;
                }
                let bit = index + 4;
                output.push((shell, face, bits[bit / 8] & (1 << (bit % 8)) != 0));
            }
        }
        Some(GroupFaces {
            faces: output,
            containers,
        })
    }

    fn backward_faces(
        &self,
        bytes: &[u8],
        group: &ConsolidatedRecord,
    ) -> Option<Vec<(usize, usize, bool)>> {
        let index = self
            .records
            .binary_search_by_key(&group.source_range().start, |r| r.source_range().start)
            .ok()?;
        let distance = backward_shell_distance(payload(bytes, &self.records[index])?)?;
        let target = self.backward_target(index, distance)?;
        let target_frame = &self.records[target];
        let (shell, expected_flags) = if target_frame.family() == Family::B
            && target_frame.flag() == Flag::Flag03
            && target_frame.class() == 0x65
            && payload(bytes, target_frame) == Some(&[0x81, 0x03, 0x05, 0x0d])
        {
            let lump = self.records.get(target + 1)?;
            if target + 2 >= self.records.len()
                || !crate::wire::records::records_are_contiguous(&self.records[target..=target + 2])
                || lump.family() != Family::B
                || lump.flag() != Flag::Flag03
                || lump.class() != 0x60
                || payload(bytes, lump) != Some(&[0x81, 0x03])
            {
                return None;
            }
            (target + 2, 1_u8)
        } else {
            (target, 3_u8)
        };
        let frame = self.records.get(shell)?;
        if frame.class() != 0x61 || frame.flag() != Flag::Flag03 {
            return None;
        }
        let (references, bits) =
            sheet_references_with_flags(payload(bytes, frame)?, frame.family(), expected_flags)?;
        let mut seen = BTreeSet::new();
        references
            .into_iter()
            .enumerate()
            .map(|(index, reference)| {
                let face = self.resolve(shell, reference, true)?;
                let frame = &self.records[face];
                if frame.class() != 0x5f
                    || frame.family() != Family::B
                    || frame.flag() != Flag::Flag03
                    || !seen.insert(face)
                {
                    return None;
                }
                let bit = index + 4;
                Some((shell, face, bits[bit / 8] & (1 << (bit % 8)) != 0))
            })
            .collect()
    }

    fn mixed_faces(
        &self,
        bytes: &[u8],
        group: &ConsolidatedRecord,
    ) -> Option<Vec<(usize, usize, bool)>> {
        let group_index = self
            .records
            .binary_search_by_key(&group.source_range().start, |r| r.source_range().start)
            .ok()?;
        let slots = payload(bytes, &self.records[group_index]).and_then(shell_slots)?;
        let mut output = Vec::new();
        let mut seen = BTreeSet::new();
        for slot in slots {
            let shell = self
                .starts
                .binary_search(&self.after(group_index).checked_add(slot)?)
                .ok()?;
            let frame = &self.records[shell];
            if frame.class() != 0x61 || frame.flag() != Flag::Flag03 {
                return None;
            }
            if !names_member_ends(payload(bytes, frame)?, frame.family()) {
                return None;
            }
            self.end_anchored_faces(bytes, shell, &mut seen, &mut output)?;
        }
        Some(output)
    }

    /// Faces of a body group whose one shell slot is not the slot after the
    /// group. The slot is the last slot of the sheet frame.
    fn distant_faces(
        &self,
        bytes: &[u8],
        group: &ConsolidatedRecord,
    ) -> Option<Vec<(usize, usize, bool)>> {
        let group_index = self
            .records
            .binary_search_by_key(&group.source_range().start, |r| r.source_range().start)
            .ok()?;
        let slots = domain_slots(payload(bytes, &self.records[group_index])?, false)?;
        let &[slot] = slots.as_slice() else {
            return None;
        };
        if slot == 0 {
            return None;
        }
        let end = self.after(group_index).checked_add(slot)?.checked_add(1)?;
        let target = self.ending_before(end)?;
        let target_frame = &self.records[target];
        let (shell, expected_flags) = if target_frame.family() == Family::B
            && target_frame.flag() == Flag::Flag03
            && target_frame.class() == 0x65
            && payload(bytes, target_frame) == Some(&[0x81, 0x03, 0x05, 0x0d])
        {
            let lump = self.records.get(target + 1)?;
            if target + 2 >= self.records.len()
                || !crate::wire::records::records_are_contiguous(&self.records[target..=target + 2])
                || lump.family() != Family::B
                || lump.flag() != Flag::Flag03
                || lump.class() != 0x60
                || payload(bytes, lump) != Some(&[0x81, 0x03])
            {
                return None;
            }
            (target + 2, Some(1_u8))
        } else {
            (target, None)
        };
        let mut output = Vec::new();
        self.end_anchored_faces_with_flags(
            bytes,
            shell,
            expected_flags,
            &mut BTreeSet::new(),
            &mut output,
        )?;
        let faces = output.iter().map(|&(_, face, _)| face).collect::<Vec<_>>();
        (!shown_wires::is_axis_system(self, bytes, group_index, &faces)).then_some(output)
    }

    /// Append the faces of a class-`61` sheet whose references name the ends of
    /// their targets.
    fn end_anchored_faces(
        &self,
        bytes: &[u8],
        shell: usize,
        seen: &mut BTreeSet<usize>,
        output: &mut Vec<(usize, usize, bool)>,
    ) -> Option<()> {
        self.end_anchored_faces_with_flags(bytes, shell, None, seen, output)
    }

    fn end_anchored_faces_with_flags(
        &self,
        bytes: &[u8],
        shell: usize,
        expected_flags: Option<u8>,
        seen: &mut BTreeSet<usize>,
        output: &mut Vec<(usize, usize, bool)>,
    ) -> Option<()> {
        let frame = self.records.get(shell)?;
        if frame.class() != 0x61 || frame.flag() != Flag::Flag03 {
            return None;
        }
        let body = payload(bytes, frame)?;
        let (references, bits) = match expected_flags {
            Some(flags) => sheet_references_with_flags(body, frame.family(), flags)?,
            None => sheet_references(body, frame.family())?,
        };
        for (index, reference) in references.into_iter().enumerate() {
            let face = self.resolve(shell, reference, true)?;
            let frame = &self.records[face];
            if frame.family() != Family::B
                || frame.class() != 0x5f
                || frame.flag() != Flag::Flag03
                || !seen.insert(face)
            {
                return None;
            }
            let bit = index + 4;
            output.push((shell, face, bits[bit / 8] & (1 << (bit % 8)) != 0));
        }
        Some(())
    }
}

pub(in crate::families::freeform) fn file_offset(
    source: &[SourceExtent],
    logical: usize,
) -> Option<usize> {
    let mut offset = logical;
    for extent in source {
        let range = extent.range();
        if offset < range.len() {
            return range.start.checked_add(offset);
        }
        offset -= range.len();
    }
    None
}

// resource-cap: MAX_VERTEX_RETRIES = 4
const MAX_VERTEX_RETRIES: usize = 3;
const ANCHOR_AGREEMENT_MM: f64 = 0.0004;
pub(super) const VERTEX_RETRY_PRIORITY: u8 = 5;
pub(super) const ROLLING_BOUNDARY_RETRY_PRIORITY: u8 = u8::MAX;
const DISPUTED_VERTEX_PENALTY: u8 = 16;

type Sites = BTreeMap<(usize, usize), BTreeMap<usize, Option<Point3>>>;

fn add_site(sites: &mut Sites, body: (usize, usize), id: usize, point: Point3) {
    sites
        .entry(body)
        .or_default()
        .entry(id)
        .and_modify(|prior| {
            if prior.is_some_and(|p| p.distance(point) > ANCHOR_AGREEMENT_MM) {
                *prior = None;
            }
        })
        .or_insert(Some(point));
}

pub(super) struct SelectedGroups {
    pub(super) source: usize,
    groups: BTreeSet<usize>,
    allocation: Rc<Allocations>,
    pub(super) legacy_bodies: BTreeSet<super::roster::RecordKey>,
    legacy_roots: BodyRoots,
    pub(super) all_hidden: bool,
}

pub(super) struct Sheets {
    pub(super) patches: Vec<Patch>,
    pub(super) wires: Vec<super::wire_body::WireBody>,
    pub(super) members: SheetMembers,
    pub(super) selection: Option<SelectedGroups>,
    pub(super) roots: BodyRoots,
    pub(super) containers: BTreeMap<(usize, usize), (usize, usize)>,
    /// The kernel tag of each face, by its source and its position.
    pub(super) tags: BTreeMap<(usize, usize), u32>,
    pub(super) selected_face_count: usize,
    pub(super) unresolved_selected_groups: usize,
    pub(super) selected_wire_count: usize,
    pub(super) shown_wires: Option<shown_wires::ShownWires>,
    pub(super) referenced_tensors: BTreeSet<usize>,
}

fn selected_indices(alloc: &Allocations, ends: &[usize]) -> Option<Vec<usize>> {
    ends.iter()
        .map(|&end| {
            let index = alloc.ending_before(end)?;
            let frame = &alloc.records[index];
            (frame.class() == 0x5b && frame.flag() == Flag::Flag13).then_some(index)
        })
        .collect()
}

fn selected_groups(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    records: &[ConsolidatedRecord],
    selection: &crate::container::body_selection::BodySelection,
) -> Result<Option<SelectedGroups>, cadmpeg_core::CodecError> {
    let extents = &sources[selection.source];
    let bytes = logical_bytes(ctx, data, extents)?;
    let allocation_starts = allocation_record_starts(&bytes);
    for journal in [Journal::Compact, Journal::Signed, Journal::Identity] {
        match selected_groups_in_journal(
            &bytes,
            extents,
            records,
            selection,
            journal,
            &allocation_starts,
        ) {
            JournalSelection::Resolved(selected) => return Ok(Some(selected)),
            JournalSelection::Competing => return Ok(None),
            JournalSelection::Unmapped => {}
        }
    }
    Ok(selected_groups_by_identity_tokens(
        &bytes,
        extents,
        selection,
        &allocation_starts,
    ))
}

fn selected_groups_by_identity_tokens(
    bytes: &[u8],
    extents: &[SourceExtent],
    selection: &crate::container::body_selection::BodySelection,
    allocation_starts: &[usize],
) -> Option<SelectedGroups> {
    if selection.allocation_ends.is_empty() {
        return None;
    }
    let mut by_token = BTreeMap::<usize, Vec<usize>>::new();
    for &start in allocation_starts {
        let Some(frame) = parse_consolidated_allocation_record(bytes, start, bytes.len()) else {
            continue;
        };
        if !matches!(frame.family(), Family::A | Family::B)
            || frame.class() != 0x5b
            || frame.flag() != Flag::Flag13
        {
            continue;
        }
        let Some(token) = identity_token(&frame) else {
            continue;
        };
        by_token.entry(token).or_default().push(start);
    }
    let mut groups = BTreeSet::new();
    let mut indices = Vec::new();
    for &end in &selection.allocation_ends {
        let starts = by_token.get(&end)?;
        if starts.len() != 1 {
            return None;
        }
        groups.insert(starts[0]);
        indices.push(starts[0]);
    }
    let journal_start = allocation_starts.first().copied().unwrap_or(0);
    let alloc =
        Allocations::read_journal(bytes, journal_start, Some(bytes.len()), Journal::Identity);
    let mut legacy_bodies = BTreeSet::new();
    let mut legacy_roots = BodyRoots::new();
    for start in indices {
        let Some(index) = alloc
            .records
            .iter()
            .position(|record| record.source_range().start == start)
        else {
            continue;
        };
        let next = index + 1;
        if payload(bytes, &alloc.records[index])
            .and_then(shell_slots)
            .as_deref()
            == Some(&[0])
            && alloc
                .records
                .get(next..next + 3)
                .is_some_and(|r| legacy_body(r, bytes))
        {
            if let Some(body) = file_offset(extents, alloc.records[next].byte_offset()) {
                legacy_bodies.insert((selection.source, body));
                if let Some(root) = file_offset(extents, alloc.records[index].byte_offset()) {
                    legacy_roots
                        .entry((selection.source, body))
                        .or_default()
                        .insert(root);
                }
            }
        }
    }
    Some(SelectedGroups {
        source: selection.source,
        groups,
        allocation: Rc::new(alloc),
        legacy_bodies,
        legacy_roots,
        all_hidden: false,
    })
}

fn allocation_record_starts(bytes: &[u8]) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut position = 0usize;
    while position < bytes.len() {
        if let Some(frame) = parse_consolidated_allocation_record(bytes, position, bytes.len()) {
            starts.push(position);
            position = frame.source_range().end;
        } else {
            position += 1;
        }
    }
    starts
}

enum JournalSelection {
    Resolved(SelectedGroups),
    Competing,
    Unmapped,
}

fn selected_groups_in_journal(
    bytes: &[u8],
    extents: &[SourceExtent],
    records: &[ConsolidatedRecord],
    selection: &crate::container::body_selection::BodySelection,
    journal: Journal,
    allocation_starts: &[usize],
) -> JournalSelection {
    let source = selection.source;
    let mut selected = None;
    let mut end = 0;
    let mut starts = std::iter::once(0)
        .chain(
            records
                .iter()
                .filter(|r| r.source_index() == source)
                .map(|r| r.source_range().start),
        )
        .chain(allocation_starts.iter().copied())
        .collect::<Vec<_>>();
    starts.sort_unstable();
    starts.dedup();
    for start in starts {
        if start < end {
            continue;
        }
        let alloc = Allocations::read_journal(bytes, start, Some(bytes.len()), journal);
        end = alloc
            .records
            .last()
            .map_or(start + 1, |r| r.source_range().end);
        let Some(indices) = selected_indices(&alloc, &selection.allocation_ends) else {
            continue;
        };
        let groups = if selection.allocation_ends.is_empty() {
            alloc
                .records
                .iter()
                .filter(|frame| {
                    frame.family() == Family::B
                        && frame.class() == 0x5b
                        && frame.flag() == Flag::Flag13
                })
                .map(|frame| frame.source_range().start)
                .collect::<BTreeSet<_>>()
        } else {
            indices
                .iter()
                .map(|&index| alloc.records[index].source_range().start)
                .collect::<BTreeSet<_>>()
        };
        let mut legacy_bodies = BTreeSet::new();
        let mut legacy_roots = BodyRoots::new();
        for index in indices {
            let next = index + 1;
            if payload(bytes, &alloc.records[index])
                .and_then(shell_slots)
                .as_deref()
                == Some(&[0])
                && alloc
                    .records
                    .get(next..next + 3)
                    .is_some_and(|r| legacy_body(r, bytes))
            {
                if let Some(body) = file_offset(extents, alloc.records[next].byte_offset()) {
                    legacy_bodies.insert((source, body));
                    if let Some(root) = file_offset(extents, alloc.records[index].byte_offset()) {
                        legacy_roots.entry((source, body)).or_default().insert(root);
                    }
                }
            }
        }
        if let Some(prior) = &mut selected {
            let prior: &mut SelectedGroups = prior;
            if prior.all_hidden {
                prior.groups.extend(groups);
                continue;
            }
            if prior.groups != groups {
                return JournalSelection::Competing;
            }
        }
        selected = Some(SelectedGroups {
            source,
            groups,
            allocation: Rc::new(alloc),
            legacy_bodies,
            legacy_roots,
            all_hidden: selection.allocation_ends.is_empty(),
        });
    }
    selected.map_or(JournalSelection::Unmapped, JournalSelection::Resolved)
}

pub(super) fn patches(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    stream: &Stream<'_>,
    carriers: &std::collections::BTreeMap<usize, usize>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Sheets, cadmpeg_core::CodecError> {
    let &Stream {
        data,
        sources,
        records,
        selection,
    } = stream;
    let selected = selection
        .map(|selection| selected_groups(ctx, data, sources, records, selection))
        .transpose()?
        .flatten();
    if selection.is_some() && selected.is_none() {
        refusal.push_body_selection_unresolved();
    }
    let shown_wires = match (selection, &selected) {
        (Some(selection), _) if selection.allocation_ends.is_empty() => {
            Some(shown_wires::ShownWires::default())
        }
        (_, Some(selected)) => {
            let extents = &sources[selected.source];
            let bytes = logical_bytes(ctx, data, extents)?;
            Some(shown_wires::ShownWires::read(selected, &bytes, extents))
        }
        _ => None,
    };
    let mut output = Vec::new();
    let mut roots = selected
        .as_ref()
        .map(|s| s.legacy_roots.clone())
        .unwrap_or_default();
    let mut containers = BTreeMap::new();
    let mut tags = BTreeMap::new();
    let mut sheet_members = SheetMembers::new();
    let mut runs = BTreeMap::new();
    let mut source_bytes = BTreeMap::new();
    let mut run_allocations = BTreeMap::new();
    let mut run_tensors: BTreeMap<(usize, usize), Rc<BTreeMap<usize, _>>> = BTreeMap::new();
    let mut tensor_refusals: BTreeMap<usize, Vec<cadmpeg_ir::report::loss::LossNote>> =
        BTreeMap::new();
    let mut referenced_tensors = BTreeSet::new();
    let mut groups = records
        .iter()
        .filter(|frame| {
            frame.family() == Family::B && frame.class() == 0x5b && frame.flag() == Flag::Flag13
        })
        .map(|frame| {
            (
                (frame.source_index(), frame.source_range().start),
                frame.byte_offset(),
            )
        })
        .collect::<BTreeMap<_, _>>();
    if let Some(selected) = &selected {
        for &start in &selected.groups {
            let physical = file_offset(&sources[selected.source], start).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(
                    "governing sheet root is outside its logical source",
                )
            })?;
            groups.entry((selected.source, start)).or_insert(physical);
        }
    }
    let mut selected_face_count = 0usize;
    let mut unresolved_selected_groups = 0usize;
    let mut selected_wire_count = 0usize;
    let mut excluded_groups = 0usize;
    let mut wires = Vec::new();
    for ((source, start), group_position) in groups {
        let extents = &sources[source];
        let bytes = match source_bytes.entry(source) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(logical_bytes(ctx, data, extents)?),
        };
        let bytes = bytes.as_ref();
        if selected.as_ref().is_some_and(|selected| {
            !selected.all_hidden && selected.source == source && !selected.groups.contains(&start)
        }) {
            if let Some(group) = parse_consolidated_allocation_record(bytes, start, bytes.len()) {
                let journal = selected
                    .as_ref()
                    .filter(|s| s.source == source)
                    .map_or(Journal::Compact, |s| s.allocation.journal);
                let identity = journal == Journal::Identity;
                let distant = selected
                    .as_ref()
                    .filter(|s| s.source == source && !s.all_hidden)
                    .and_then(|s| s.allocation.distant_faces(bytes, &group));
                if distant.is_some()
                    || root(&group, bytes)
                    || backward_root(&group, bytes)
                    || (identity
                        && (identity_root(&group, bytes) || identity_backward_root(&group, bytes)))
                {
                    excluded_groups += 1;
                }
            }
            continue;
        }
        let Some(group) = parse_consolidated_allocation_record(bytes, start, bytes.len()) else {
            unresolved_selected_groups += 1;
            continue;
        };
        let group = &group;
        let journal = selected
            .as_ref()
            .filter(|selected| selected.source == source)
            .map_or(Journal::Compact, |selected| selected.allocation.journal);
        let identity = journal == Journal::Identity;
        let governing = selected
            .as_ref()
            .filter(|s| s.source == source && !s.all_hidden);
        let distant = governing.and_then(|s| {
            Some((
                Rc::clone(&s.allocation),
                s.allocation.distant_faces(bytes, group)?,
            ))
        });
        if distant.is_none()
            && !root(group, bytes)
            && !backward_root(group, bytes)
            && !(identity && (identity_root(group, bytes) || identity_backward_root(group, bytes)))
        {
            if selected
                .as_ref()
                .is_some_and(|s| s.source == source && s.groups.contains(&start))
            {
                let mut decoded_wire = None;
                if let Some(slots) = payload(bytes, group).and_then(|p| domain_slots(p, false)) {
                    let run_start = run_reaching(
                        runs.entry(source)
                            .or_insert_with(|| journal_runs(bytes, records, source, journal)),
                        start,
                    );
                    let alloc =
                        Rc::clone(run_allocations.entry((source, run_start)).or_insert_with(
                            || {
                                Rc::new(Allocations::read_journal(
                                    bytes,
                                    run_start,
                                    Some(bytes.len()),
                                    journal,
                                ))
                            },
                        ));
                    if let Ok(group_index) = alloc
                        .records
                        .binary_search_by_key(&group.source_range().start, |r| {
                            r.source_range().start
                        })
                    {
                        decoded_wire = super::wire_body::decode_body(
                            bytes,
                            &alloc.records,
                            super::wire_body::WireRoot {
                                group_index,
                                source,
                                physical: group_position,
                            },
                            &slots,
                            |idx, reference, end_anchored| {
                                alloc.resolve(idx, reference, end_anchored)
                            },
                            |pos| file_offset(extents, pos),
                        );
                    }
                }
                if let Some(wire) = decoded_wire {
                    selected_wire_count += 1;
                    wires.push(wire);
                } else {
                    unresolved_selected_groups += 1;
                }
            } else {
                unresolved_selected_groups += 1;
            }
            continue;
        }
        let backward =
            backward_root(group, bytes) || (identity && identity_backward_root(group, bytes));
        let mut end_anchored = backward || distant.is_some();
        let (run_key, alloc, members, group_containers) = if let Some((alloc, members)) = distant {
            let run_start = alloc
                .records
                .first()
                .map_or(start, |record| record.source_range().start);
            (
                Some((source, run_start)),
                alloc,
                Some(members),
                BTreeMap::new(),
            )
        } else if let Some(selected) = governing.filter(|_| backward) {
            let alloc = Rc::clone(&selected.allocation);
            let run_start = alloc
                .records
                .first()
                .map_or(start, |record| record.source_range().start);
            let members = alloc.backward_faces(bytes, group);
            (Some((source, run_start)), alloc, members, BTreeMap::new())
        } else if backward {
            let seed = records
                .windows(3)
                .find(|frames| {
                    frames[0].source_index() == source
                        && frames[0].source_range().start < group.source_range().start
                        && legacy_body(frames, data)
                })
                .map_or(group.source_range().start, |frames| {
                    frames[0].source_range().start
                });
            let start = run_reaching(
                runs.entry(source)
                    .or_insert_with(|| journal_runs(bytes, records, source, journal)),
                seed,
            );
            let alloc = Rc::new(Allocations::read_journal(
                bytes,
                start,
                Some(group.source_range().end),
                journal,
            ));
            let members = alloc.backward_faces(bytes, group);
            (None, alloc, members, BTreeMap::new())
        } else {
            let run_start = run_reaching(
                runs.entry(source)
                    .or_insert_with(|| journal_runs(bytes, records, source, journal)),
                start,
            );
            let alloc = governing.map_or_else(
                || {
                    Rc::clone(
                        run_allocations
                            .entry((source, run_start))
                            .or_insert_with(|| {
                                Rc::new(Allocations::read_journal(
                                    bytes,
                                    run_start,
                                    Some(bytes.len()),
                                    journal,
                                ))
                            }),
                    )
                },
                |selected| Rc::clone(&selected.allocation),
            );
            let run_start = alloc
                .records
                .first()
                .map_or(run_start, |record| record.source_range().start);
            if let Some(GroupFaces {
                faces: members,
                containers: group_containers,
            }) = alloc.faces_and_containers_from_group(bytes, group, governing.is_some())
            {
                if payload(bytes, group).is_some_and(is_uncompressed_group) {
                    end_anchored = true;
                }
                (
                    Some((source, run_start)),
                    alloc,
                    Some(members),
                    group_containers,
                )
            } else {
                let group_index = alloc
                    .records
                    .binary_search_by_key(&group.source_range().start, |r| r.source_range().start)
                    .ok();
                let mixed = group_index
                    .and_then(|idx| alloc.records.get(idx + 1))
                    .is_some_and(|frame| {
                        frame.class() == 0x61
                            && payload(bytes, frame)
                                .is_some_and(|p| names_member_ends(p, frame.family()))
                    });
                if !mixed {
                    unresolved_selected_groups += 1;
                    continue;
                }
                let members = alloc.mixed_faces(bytes, group);
                end_anchored = true;
                (Some((source, run_start)), alloc, members, BTreeMap::new())
            }
        };
        let Some(members) = members else {
            unresolved_selected_groups += 1;
            continue;
        };
        selected_face_count += members.len();
        let prefer_ends = !end_anchored
            && governing.is_some()
            && alloc.supports_precede_group(bytes, group, &members);
        let readings = RefCell::new(BTreeSet::new());
        let resolve_geometry = |index, reference| {
            alloc.resolve_geometry(index, reference, end_anchored, prefer_ends, &readings)
        };
        let resolve = |index, reference, family, class| {
            let target = resolve_geometry(index, reference)?;
            let frame = alloc.records.get(target)?;
            (frame.family() == family && frame.class() == class).then_some(target)
        };
        let physical = |position| file_offset(extents, position);
        let decode_uncached =
            |uncached: &[ConsolidatedRecord],
             tensor_refusals: &mut BTreeMap<usize, Vec<cadmpeg_ir::report::loss::LossNote>>|
             -> Result<BTreeMap<usize, _>, cadmpeg_core::CodecError> {
                let mut decoded = BTreeMap::new();
                for frame in uncached {
                    let mut local = crate::nurbs::LaneRefusals::new();
                    for surface in crate::families::a5a8::records::a5_owned_surfaces_from_records(
                        bytes,
                        std::slice::from_ref(frame),
                        &mut local,
                    )? {
                        decoded.insert(surface.pos, surface.geometry);
                    }
                    let notes = local.take_notes();
                    if !notes.is_empty() {
                        if let Some(pos) = physical(frame.byte_offset()) {
                            tensor_refusals.entry(pos).or_default().extend(notes);
                        }
                    }
                }
                Ok(decoded)
            };
        let tensors = if let Some(key) = run_key {
            match run_tensors.entry(key) {
                Entry::Occupied(entry) => Rc::clone(entry.get()),
                Entry::Vacant(entry) => {
                    let uncached = alloc
                        .records
                        .iter()
                        .filter(|frame| {
                            frame.family() == Family::A
                                && frame.class() == 0x34
                                && physical(frame.byte_offset())
                                    .is_some_and(|pos| !carriers.contains_key(&pos))
                        })
                        .cloned()
                        .collect::<Vec<_>>();
                    let mut decoded = decode_uncached(&uncached, &mut tensor_refusals)?;
                    for frame in &uncached {
                        if let Entry::Vacant(slot) = decoded.entry(frame.byte_offset()) {
                            if let Some(surface) = payload(bytes, frame)
                                .and_then(super::sheet_carrier::uncompressed_nurbs_surface)
                            {
                                slot.insert(surface);
                            }
                        }
                    }
                    Rc::clone(entry.insert(Rc::new(decoded)))
                }
            }
        } else {
            let uncached = alloc
                .records
                .iter()
                .filter(|frame| {
                    frame.family() == Family::A
                        && frame.class() == 0x34
                        && physical(frame.byte_offset())
                            .is_some_and(|pos| !carriers.contains_key(&pos))
                })
                .cloned()
                .collect::<Vec<_>>();
            Rc::new(decode_uncached(&uncached, &mut tensor_refusals)?)
        };
        let trim_source = Source {
            bytes,
            records: &alloc.records,
            resolve: resolve_geometry,
            physical,
            tensors: &tensors,
            rolling: RollingSupports::default(),
        };
        let start = output.len();
        let mut pending = Vec::new();
        let mut native_faces = BTreeMap::new();
        let mut primary = witnesses::PrimarySites::default();
        let mut endpoints = endpoint_sites::EndpointSites::default();
        for (shell, face, opposed) in members {
            let Some(face_pos) = physical(alloc.records[face].byte_offset()) else {
                continue;
            };
            let Some(shell_pos) = physical(alloc.records[shell].byte_offset()) else {
                continue;
            };
            let member = Member {
                body: (source, shell_pos),
                forward: !opposed,
            };
            roots.entry(member.body).or_default().insert(group_position);
            if let Some(&(container_idx, shell_order)) = group_containers.get(&shell) {
                if let Some(container_pos) = physical(alloc.records[container_idx].byte_offset()) {
                    containers
                        .entry(member.body)
                        .or_insert((container_pos, shell_order));
                }
            }
            let owners = sheet_members
                .entry((source, alloc.records[face].source_range().start))
                .or_default();
            if !owners.contains(&member) {
                owners.push(member);
            }
            native_faces.insert(face_pos, (face, member));
            if let Ok(tag) = u32::try_from(alloc.after(face)) {
                tags.insert((source, face_pos), tag);
            }
            let rectangle = boundary(bytes, &alloc.records, face, resolve, physical, true)
                .and_then(|boundary| {
                    fit(
                        ir,
                        *carriers.get(&boundary.carrier)?,
                        face_pos,
                        member,
                        &boundary,
                    )
                });
            if let Some(patch) = rectangle {
                output.push(patch);
                continue;
            }
            trim_source.record_referenced_tensors(face, &mut referenced_tensors);
            let Some(decoded) = trim_source.decode(ir, face, member, carriers, refusal) else {
                continue;
            };
            for site @ (vertex, _, point, explicit, _) in decoded.endpoint_sites() {
                if explicit {
                    primary.record(member.body, face_pos, std::iter::once((vertex, point)));
                }
                endpoints.record(member.body, face_pos, site);
            }
            if let Some(patch) = decoded.patch(ir, None) {
                output.push(patch);
            } else {
                pending.push(decoded);
            }
        }
        for _ in 0..MAX_VERTEX_RETRIES {
            if pending.is_empty() {
                break;
            }
            let mut witnesses = Sites::new();
            for patch in &output[start..] {
                for side in &patch.sides {
                    for (id, point) in side.vertices {
                        add_site(&mut witnesses, patch.body, id, point);
                    }
                }
            }
            let witnesses = witnesses
                .into_iter()
                .map(|(body, vertices)| {
                    (
                        body,
                        vertices
                            .into_iter()
                            .filter_map(|(id, point)| Some((id, point?)))
                            .collect(),
                    )
                })
                .collect::<std::collections::BTreeMap<_, _>>();
            let before = output.len();
            pending.retain_mut(|face| {
                let Some(vertices) = witnesses.get(&face.member.body) else {
                    return true;
                };
                let Some(mut patch) = face.retry(ir, vertices) else {
                    return true;
                };
                patch.priority = VERTEX_RETRY_PRIORITY;
                output.push(patch);
                false
            });
            if output.len() == before {
                break;
            }
        }
        if !pending.is_empty() {
            let mut edges = BTreeMap::<_, BTreeMap<_, _>>::new();
            for patch in &output[start..] {
                let by_edge = edges.entry(patch.body).or_default();
                for side in &patch.sides {
                    by_edge.entry(side.edge).or_insert(side);
                }
            }
            let recovered = pending
                .iter()
                .filter_map(|face| face.recover_from_shell_edges(edges.get(&face.member.body)?))
                .collect::<Vec<_>>();
            output.extend(recovered);
        }
        let mut disputed = witnesses::disputed(&output[start..]);
        primary.corroborate(&mut disputed);
        let mut paired_stations = BTreeMap::<_, Option<Point3>>::new();
        for patch in &output[start..] {
            let Some((vertex, point)) = patch.recovery.paired_station_vertex else {
                continue;
            };
            paired_stations
                .entry((patch.body, vertex))
                .and_modify(|prior| {
                    if prior.is_some_and(|prior| prior.distance(point) > super::GAP_MM) {
                        *prior = None;
                    }
                })
                .or_insert(Some(point));
        }
        for ((body, vertex), point) in paired_stations {
            if let Some(point) = point {
                disputed
                    .entry(body)
                    .or_default()
                    .entry(vertex)
                    .or_insert(point);
            }
        }
        let plane_sites = endpoints.plane_refit_sites(&output[start..]);
        if !disputed.is_empty() || !plane_sites.is_empty() {
            let mut edges = BTreeMap::<_, BTreeMap<_, Vec<_>>>::new();
            for patch in &output[start..] {
                let by_edge = edges.entry(patch.body).or_default();
                for side in &patch.sides {
                    by_edge
                        .entry(side.edge)
                        .or_default()
                        .push((patch.face, side));
                }
            }
            let mut replacements = Vec::new();
            for (index, patch) in output[start..].iter().enumerate() {
                let common_sites = disputed.get(&patch.body);
                let plane_sites = plane_sites.get(&patch.face);
                let combined;
                let sites = match (common_sites, plane_sites) {
                    (Some(common), Some(plane)) => {
                        combined = common
                            .iter()
                            .chain(plane.iter())
                            .map(|(&v, &p)| (v, p))
                            .collect();
                        &combined
                    }
                    (Some(sites), None) | (None, Some(sites)) => sites,
                    (None, None) => continue,
                };
                if !witnesses::disagrees(patch, sites) {
                    continue;
                }
                let (face, member) = native_faces[&patch.face];
                let recovered = trim_source
                    .decode(ir, face, member, carriers, refusal)
                    .and_then(|face| {
                        face.patch(ir, Some(sites))
                            .filter(|refitted| !witnesses::disagrees(refitted, sites))
                            .or_else(|| face.recover_rolling_boundary(ir, Some(sites)))
                    })
                    .filter(|refitted| !witnesses::disagrees(refitted, sites))
                    .or_else(|| witnesses::repair_boundary(patch, sites, edges.get(&patch.body)?));
                replacements.push((index, recovered));
            }
            for (index, replacement) in replacements {
                let patch = &mut output[start + index];
                if let Some(mut refitted) = replacement {
                    refitted.priority = patch.priority;
                    *patch = refitted;
                } else {
                    patch.priority = patch
                        .priority
                        .checked_add(DISPUTED_VERTEX_PENALTY)
                        .ok_or_else(|| {
                            cadmpeg_core::CodecError::malformed("CATIA patch priority overflow")
                        })?;
                }
            }
        }
        output.extend(
            pending
                .iter()
                .filter_map(|face| face.recover_rolling_boundary(ir, None)),
        );
        if !pending.is_empty() {
            let sites = witnesses::retry_sites(&output[start..]);
            pending.retain_mut(|face| {
                let Some(vertices) = sites.get(&face.member.body) else {
                    return true;
                };
                let Some(mut patch) = face.retry(ir, vertices) else {
                    return true;
                };
                patch.priority = VERTEX_RETRY_PRIORITY;
                output.push(patch);
                false
            });
        }
        endpoints.resolve(&mut output[start..]);
        let mut edge_uses = BTreeMap::<_, BTreeMap<_, Vec<_>>>::new();
        for patch in &output[start..] {
            for side in &patch.sides {
                edge_uses
                    .entry(patch.body)
                    .or_default()
                    .entry(side.edge)
                    .or_default()
                    .push((patch.face, side));
            }
        }
        let refits = output[start..]
            .iter()
            .filter_map(|patch| {
                if !matches!(
                    patch.surface_fit,
                    Some(super::SheetSurfaceFit::RollingBall { .. })
                ) {
                    return None;
                }
                let by_edge = edge_uses.get(&patch.body)?;
                let mut peers = BTreeMap::new();
                let mut conflict = false;
                for side in &patch.sides {
                    let mut uses = by_edge
                        .get(&side.edge)?
                        .iter()
                        .filter(|(face, _)| *face != patch.face);
                    let (_, peer) = *uses.next()?;
                    if uses.next().is_some() {
                        return None;
                    }
                    conflict |= side.vertices.iter().any(|(id, point)| {
                        peer.vertices.iter().any(|(other, anchor)| {
                            id == other
                                && point.distance(*anchor)
                                    > super::transfer::MAX_CORROBORATED_VERTEX_GAP_MM
                        })
                    });
                    peers.insert(side.edge, peer);
                }
                if !conflict {
                    return None;
                }
                let (face, member) = *native_faces.get(&patch.face)?;
                let mut refit = trim_source
                    .decode(ir, face, member, carriers, refusal)?
                    .recover_from_shell_edges(&peers)?;
                refit.priority = ROLLING_BOUNDARY_RETRY_PRIORITY;
                Some(refit)
            })
            .collect::<Vec<_>>();
        output.extend(refits);
        alloc.report_readings(source, &readings, refusal);
    }
    let scope_tensor_refusals = selected.as_ref().is_some_and(|s| !s.all_hidden);
    for (pos, notes) in tensor_refusals {
        if !scope_tensor_refusals || referenced_tensors.contains(&pos) {
            refusal.extend(notes);
        }
    }
    refusal.push_unselected_bodies_retained(excluded_groups, "consolidated class-5b flag-13");
    Ok(Sheets {
        patches: output,
        wires,
        members: sheet_members,
        selection: selected,
        roots,
        containers,
        tags,
        selected_face_count,
        unresolved_selected_groups,
        selected_wire_count,
        shown_wires,
        referenced_tensors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::records::parse_consolidated_record;

    mod governing_roots;
    mod governing_supports;

    #[test]
    fn wide_vertex_roster_crosses_weighted_allocations_and_stays_in_source() {
        let mut bytes = vec![0xb2, 3, 0x5d, 5, 5, 0x0e, 0, 0, 1, 0];
        bytes.extend([0xa8, 3, 0x32, 0, 0, 0, 0, 0x0c, 0, 0, 1]);
        let roster_at = bytes.len();
        bytes.extend([0xb2, 3, 0x05, 2, 5, 0x81, 3]);
        bytes.extend([0xb2, 3, 0x06, 12, 5, 0x82, 5, 3, 0x80]);
        bytes.extend(0.5_f64.to_le_bytes());
        bytes.extend([0xb2, 3, 0x18, 0, 5]);
        let domain = super::super::stations::Domain {
            range: [0.0, 1.0],
            knots: None,
            line: true,
        };
        let resolve_station = |bytes: &[u8], end| {
            let alloc = Allocations::read(bytes, 0, end);
            super::super::stations::wide_parameter(
                bytes,
                &alloc.records,
                0,
                4,
                domain,
                &|i, r| alloc.resolve(i, r, true),
                &mut crate::nurbs::LaneRefusals::new(),
            )
        };
        assert_eq!(resolve_station(&bytes, Some(bytes.len())), Some(0.5));
        assert_eq!(resolve_station(&bytes, Some(roster_at)), None);
        bytes[roster_at + 2] = 0x06;
        assert_eq!(resolve_station(&bytes, Some(bytes.len())), None);
    }

    #[test]
    fn visible_body_addresses_select_allocation_ends_and_require_body_types() {
        let bytes = [
            0xb2, 0x13, 0x5b, 0, 5, 0xb2, 3, 0x25, 0, 0x0d, 0xb2, 0x13, 0x5b, 0, 5,
        ];
        let alloc = Allocations::read(&bytes, 0, Some(bytes.len()));
        assert_eq!(selected_indices(&alloc, &[5]), Some(vec![2]));
        assert_eq!(selected_indices(&alloc, &[1, 5]), Some(vec![0, 2]));
        assert!(selected_indices(&alloc, &[1, 4]).is_none());
        assert!(selected_indices(&alloc, &[3]).is_none());
    }

    #[test]
    fn visible_body_addresses_accept_wide_family_body_frames() {
        let bytes = [
            0xb2, 0x13, 0x5b, 0, 5, 0xa5, 0x13, 0x5b, 0, 0, 0, 0, 5, 0xa5, 3, 0x5b, 0, 0, 0, 0, 5,
        ];
        let alloc = Allocations::read(&bytes, 0, Some(bytes.len()));
        assert_eq!(selected_indices(&alloc, &[1, 2]), Some(vec![0, 1]));
        assert!(selected_indices(&alloc, &[1, 3]).is_none());
    }

    #[test]
    fn visible_body_selection_rejects_competing_allocation_sequences() {
        let bytes = [0xb2, 0x13, 0x5b, 0, 5, 0xff, 0xb2, 0x13, 0x5b, 0, 5];
        let sources = vec![vec![
            SourceExtent::within(&bytes, 0, bytes.len()).expect("source")
        ]];
        let records = crate::wire::records::consolidated_records_in_sources(&bytes, &sources)
            .expect("records");
        let selection = crate::container::body_selection::BodySelection {
            source: 0,
            allocation_ends: vec![1],
        };
        crate::test_support::with_service_context(|ctx| {
            assert!(selected_groups(ctx, &bytes, &sources, &records, &selection)
                .expect("selection")
                .is_none());
        });
    }

    #[test]
    fn visible_body_addresses_follow_signed_header_deltas() {
        let bytes = [
            0xb2, 0x13, 0x5b, 1, 0x09, 0x81, 0xb2, 0x03, 0x25, 1, 0x03, 0x00, 0xb2, 0x13, 0x5b, 1,
            0x09, 0x81,
        ];
        let compact = Allocations::read(&bytes, 0, Some(bytes.len()));
        assert!(selected_indices(&compact, &[3]).is_none());
        let signed = Allocations::read_journal(&bytes, 0, Some(bytes.len()), Journal::Signed);
        assert_eq!(selected_indices(&signed, &[3]), Some(vec![2]));
        assert_eq!(selected_indices(&signed, &[2]), Some(vec![0]));
        assert!(selected_indices(&signed, &[1]).is_none());
    }

    #[test]
    fn visible_body_addresses_follow_identity_header_tokens() {
        let mut bytes = vec![0xb5, 0x13, 0x5b, 1, 2, 0, 0, 0, 0x81];
        bytes.extend([0xb5, 0x03, 0x18, 1, 3, 0, 0, 0, 0x00]);
        bytes.extend([0xb5, 0x13, 0x5b, 1, 5, 0, 0, 0, 0x81]);
        let compact = Allocations::read(&bytes, 0, Some(bytes.len()));
        assert!(selected_indices(&compact, &[5]).is_none());
        let identity = Allocations::read_journal(&bytes, 0, Some(bytes.len()), Journal::Identity);
        assert_eq!(selected_indices(&identity, &[2, 5]), Some(vec![0, 2]));
        assert!(selected_indices(&identity, &[3]).is_none());
        assert!(selected_indices(&identity, &[4]).is_none());
        let mut prefixed = vec![0xff, 0xff];
        prefixed.extend(bytes.clone());
        let sources = vec![vec![
            SourceExtent::within(&prefixed, 0, prefixed.len()).expect("source")
        ]];
        let records = crate::wire::records::consolidated_records_in_sources(&prefixed, &sources)
            .expect("records");
        let selection = crate::container::body_selection::BodySelection {
            source: 0,
            allocation_ends: vec![2, 5],
        };
        crate::test_support::with_service_context(|ctx| {
            let selected = selected_groups(ctx, &prefixed, &sources, &records, &selection)
                .expect("selection")
                .expect("resolved");
            assert_eq!(selected.groups, [2, 2 + 9 + 9].into_iter().collect());
        });
        let mut gapped = bytes.clone();
        gapped.push(0xff);
        let second = gapped.len();
        gapped.extend([0xb5, 0x13, 0x5b, 1, 8, 0, 0, 0, 0x81]);
        let sources = vec![vec![
            SourceExtent::within(&gapped, 0, gapped.len()).expect("source")
        ]];
        let records = crate::wire::records::consolidated_records_in_sources(&gapped, &sources)
            .expect("records");
        let selection = crate::container::body_selection::BodySelection {
            source: 0,
            allocation_ends: vec![2, 8],
        };
        crate::test_support::with_service_context(|ctx| {
            let selected = selected_groups(ctx, &gapped, &sources, &records, &selection)
                .expect("selection")
                .expect("resolved");
            assert_eq!(selected.groups, [0, second].into_iter().collect());
        });
    }

    #[test]
    fn resolved_visible_list_omits_unnamed_sheet_root() {
        let mut bytes = vec![0xb2, 0x13, 0x5b, 29, 5, 0x81, 0x09, 5, 1];
        bytes.extend([0; 24]);
        bytes.push(3);
        let root_at = 0usize;
        let named_at = bytes.len();
        bytes.extend([0xb2, 0x13, 0x5b, 0, 5]);
        let root = parse_consolidated_record(&bytes, root_at, bytes.len()).expect("root");
        assert!(backward_root(&root, &bytes));
        let sources = vec![vec![
            SourceExtent::within(&bytes, 0, bytes.len()).expect("source")
        ]];
        let records = crate::wire::records::consolidated_records_in_sources(&bytes, &sources)
            .expect("records");
        let named_selection = crate::container::body_selection::BodySelection {
            source: 0,
            allocation_ends: vec![2],
        };
        let root_selection = crate::container::body_selection::BodySelection {
            source: 0,
            allocation_ends: vec![1],
        };
        crate::test_support::with_service_context(|ctx| {
            let named = selected_groups(ctx, &bytes, &sources, &records, &named_selection)
                .expect("selection")
                .expect("resolved");
            assert!(named.groups.contains(&named_at));
            assert!(!named.groups.contains(&root_at));
            let root_only = selected_groups(ctx, &bytes, &sources, &records, &root_selection)
                .expect("selection")
                .expect("resolved");
            assert!(root_only.groups.contains(&root_at));
            assert!(!root_only.groups.contains(&named_at));
        });
    }

    #[test]
    fn sheet_references_reach_allocations_before_the_legacy_body() {
        let mut bytes = vec![0xb2, 3, 0x5f, 0, 5];
        bytes.extend([0xa8, 3, 0x32, 0, 0, 0, 0, 0x0c, 4, 0, 0]);
        let seed = bytes.len();
        bytes.extend([0xb2, 3, 0x65, 4, 5, 0x81, 3, 5, 0x0d]);
        bytes.extend([0xb2, 3, 0x60, 2, 5, 0x81, 3]);
        bytes.extend([0xa5, 3, 0x61, 7, 0, 0, 0, 5, 0x18, 1, 0, 3, 0, 0x11, 3]);
        bytes.extend([0xb2, 3, 0x5f, 0, 5]);
        bytes.extend([
            0xa5, 3, 0x61, 8, 0, 0, 0, 9, 0x18, 2, 0, 0x29, 0x09, 0, 0x13, 3,
        ]);
        let group_at = bytes.len();
        bytes.extend([0xb2, 0x13, 0x5b, 29, 5, 0x81, 5, 5, 1]);
        bytes.extend([0; 24]);
        bytes.push(3);
        let group =
            parse_consolidated_record(&bytes, group_at, bytes.len()).expect("backward sheet owner");
        let partial = Allocations::read(&bytes, seed, Some(bytes.len()));
        assert!(partial.backward_faces(&bytes, &group).is_none());
        let complete = Allocations::read(&bytes, 0, Some(bytes.len()));
        assert_eq!(
            run_reaching(
                &journal_runs(&bytes, &complete.records, 0, Journal::Compact),
                seed
            ),
            0
        );
        assert_eq!(
            complete.backward_faces(&bytes, &group),
            Some(vec![(6, 0, true), (6, 5, false)])
        );
    }

    #[test]
    fn allocation_run_prefix_stops_at_unframed_bytes() {
        let bytes = [0xb2, 3, 0x5f, 0, 5, 0xff, 0xb2, 3, 0x5f, 0, 5];
        let records = [0, 6].map(|offset| {
            parse_consolidated_record(&bytes, offset, bytes.len()).expect("native frame")
        });
        assert_eq!(
            journal_runs(&bytes, &records, 0, Journal::Compact),
            [(0, 0), (5, 0), (6, 6), (11, 6)]
        );
    }

    #[test]
    fn backward_sheet_owner_keeps_new_and_reused_face_occurrences() {
        let mut bytes = vec![0xb2, 3, 0x5f, 0, 5];
        bytes.extend([0xa8, 3, 0x32, 0, 0, 0, 0, 0x0c, 4, 0, 0]);
        bytes.extend([
            0xa5, 3, 0x61, 8, 0, 0, 0, 9, 0x18, 2, 0, 3, 0x19, 0, 0x13, 3,
        ]);
        bytes.extend([0xb2, 3, 0x5f, 0, 5]);
        let group_at = bytes.len();
        bytes.extend([0xb2, 0x13, 0x5b, 29, 5, 0x81, 0x09, 5, 1]);
        bytes.extend([0; 24]);
        bytes.push(3);
        let group =
            parse_consolidated_record(&bytes, group_at, bytes.len()).expect("backward sheet owner");
        assert!(backward_root(&group, &bytes));
        let alloc = Allocations::read(&bytes, 0, Some(bytes.len()));
        assert_eq!(
            alloc.backward_faces(&bytes, &group),
            Some(vec![(2, 3, true), (2, 0, false)])
        );
    }

    #[test]
    fn backward_sheet_roster_crosses_wide_a_frames_and_intervening_allocations() {
        for (reference, trailer) in [(vec![4, 3], vec![8, 0x64, 0x28]), (vec![0x0d], vec![3])] {
            let mut bytes = vec![0xb2, 3, 0x5f, 0, 5];
            let wide_at = bytes.len();
            bytes.extend([0xa8, 3, 0x32, 0, 0, 0, 0, 0x0c, 4, 0, 0]);
            bytes.extend([0xa5, 3, 0x61, 7, 0, 0, 0, 5, 0x18, 1, 0, 0x15, 0, 0x13, 3]);
            bytes.extend([0xb2, 3, 0x25, 1, 9, 0]);
            let group_at = bytes.len();
            let length = u8::try_from(27 + reference.len() + trailer.len()).expect("group length");
            bytes.extend([0xb2, 0x13, 0x5b, length, 5, 0x81]);
            bytes.extend(&reference);
            bytes.extend([5, 1]);
            bytes.extend([0; 24]);
            bytes.extend(trailer);
            assert!(parse_consolidated_record(&bytes, wide_at, bytes.len()).is_none());
            let group = parse_consolidated_record(&bytes, group_at, bytes.len())
                .expect("sheet group frame");
            assert!(backward_root(&group, &bytes));
            let alloc = Allocations::read(&bytes, 0, Some(bytes.len()));
            assert_eq!(alloc.records.len(), 5);
            assert_eq!(
                alloc.backward_faces(&bytes, &group),
                Some(vec![(2, 0, true)])
            );

            if reference.len() == 2 {
                bytes[group_at + 7] = 2;
            } else {
                bytes[group_at + 6] = 0x09;
            }
            let group = parse_consolidated_record(&bytes, group_at, bytes.len())
                .expect("sheet group frame");
            let alloc = Allocations::read(&bytes, 0, Some(bytes.len()));
            assert!(alloc.backward_faces(&bytes, &group).is_none());
        }
    }

    #[test]
    fn owned_sheet_roster_resolves_new_and_reused_faces_in_occurrence_order() {
        let mut bytes = vec![0xb2, 3, 0x5f, 0, 5];
        bytes.extend([0xa8, 3, 0x32, 0, 0, 0, 0, 0x0c, 4, 0, 0]);
        let group_at = bytes.len();
        bytes.extend([0xb2, 0x13, 0x5b, 29, 5, 0x81, 3, 5, 1]);
        bytes.extend([0; 24]);
        bytes.push(3);
        let roster_at = bytes.len();
        bytes.extend([
            0xa5, 3, 0x61, 8, 0, 0, 0, 9, 0x18, 2, 0, 3, 0x1d, 0, 0x13, 3,
        ]);
        bytes.extend([0xb2, 3, 0x5f, 0, 5]);
        let group =
            parse_consolidated_record(&bytes, group_at, bytes.len()).expect("sheet group frame");
        assert!(root(&group, &bytes));
        let alloc = Allocations::read(&bytes, 0, Some(bytes.len()));
        assert_eq!(
            alloc.mixed_faces(&bytes, &group),
            Some(vec![(3, 4, true), (3, 0, false)])
        );
        bytes[roster_at + 12] = 0x19;
        let alloc = Allocations::read(&bytes, 0, Some(bytes.len()));
        assert!(alloc.mixed_faces(&bytes, &group).is_none());
        bytes[roster_at + 2] = 0x5c;
        assert!(!root(&group, &bytes));
    }

    #[test]
    fn backward_sheet_roster_selects_allocation_ends_in_roster_order() {
        let mut bytes = vec![
            0xb2, 3, 0x5f, 0, 0x0d, // Three slots.
            0xb5, 3, 0x20, 0, 0x0c, 4, 0, 0, // Four slots.
            0xb2, 3, 0x5f, 0, 0x05, // One slot.
            0xa5, 3, 0x61, 8, 0, 0, 0, 0x09, // Two slots.
            0x18, 2, 0, 0x09, 0x1d, 0, 0x23, 3,
        ];
        let group_at = bytes.len();
        bytes.extend([0xb3, 0x13, 0x5b, 32, 0x04, 5, 0x81, 0x04, 5, 5, 1]);
        bytes.extend([0; 24]);
        bytes.extend([0x08, 0x64, 0x28]);
        let group = parse_consolidated_record(&bytes, group_at, bytes.len())
            .expect("valid fixture sheet group");
        assert!(backward_root(&group, &bytes));
        let alloc = Allocations::read(&bytes, 0, Some(bytes.len()));
        assert_eq!(
            alloc.backward_faces(&bytes, &group),
            Some(vec![(3, 2, false), (3, 0, true)])
        );
        let forward = AllocationReference {
            value: 3,
            encoding: AllocationReferenceEncoding::OwnedChild,
        };
        assert_eq!(alloc.resolve(0, forward, true), Some(1));
        assert_eq!(alloc.resolve(0, forward, false), None);

        bytes[30] = 0x09;
        assert!(alloc.backward_faces(&bytes, &group).is_none());
        bytes[30] = 0x21;
        assert!(alloc.backward_faces(&bytes, &group).is_none());
    }

    #[test]
    fn wide_sheet_roster_retains_three_byte_slots_and_member_bits() {
        let sheet = [0x18, 2, 0, 3, 0x0e, 0x00, 0x01, 0x01, 0, 0x23, 3];
        let (slots, bits) = roster(&sheet, Family::A).expect("valid fixture sheet group");
        assert_eq!(slots, [0, 0x10100]);
        assert_eq!(bits, [0x23]);
        assert!(wide_roster(&sheet, 1).is_none());

        let mut invalid = sheet;
        invalid[9] |= 0x80;
        assert!(roster(&invalid, Family::A).is_none());
    }

    #[test]
    fn governing_forward_roster_resolves_support_before_the_group() {
        let mut bytes = vec![0xb2, 3, 0x27, 0, 5, 0xb2, 0x13, 0x5b, 0, 5];
        let group_end = bytes.len();
        bytes.extend([0xb2, 3, 0x61, 5, 5, 0x81, 3, 0, 0x13, 3]);
        bytes.extend([0xb2, 3, 0x5f, 4, 5, 0x82, 0x0d, 3, 5]);
        let local = Allocations::read(&bytes, group_end, Some(bytes.len()));
        let full = Allocations::read(&bytes, 0, Some(bytes.len()));
        let members = local.faces(&bytes, &[0], true).expect("governing roster");
        assert_eq!(members, [(0, 1, true)]);
        let face_start = local.records[members[0].1].source_range().start;
        assert_eq!(full.records[3].source_range().start, face_start);
        let reference = AllocationReference {
            value: 3,
            encoding: AllocationReferenceEncoding::BackwardDistance,
        };
        assert_eq!(full.resolve(3, reference, true), Some(0));
        assert_eq!(local.resolve(1, reference, true), None);
    }

    #[test]
    fn sheet_group_uses_per_roster_bits_and_exact_allocation_starts() {
        let mut bytes = vec![0xb2, 0x13, 0x5b, 33, 5, 0x82, 3, 0x06, 5, 9, 1];
        bytes.extend([0; 24]);
        bytes.extend([0x08, 0xd6, 0x28]);
        let root_frame =
            parse_consolidated_record(&bytes, 0, bytes.len()).expect("valid fixture sheet group");
        assert!(root(&root_frame, &bytes));
        let start = bytes.len();
        let first_roster = [0xa5, 3, 0x61, 7, 0, 0, 0, 5, 0x08, 2, 3, 0x0f, 0, 0x23, 3];
        let face = [0xb2, 3, 0x5f, 4, 5, 0x82, 0x07, 3, 5];
        let multi = [0xb2, 3, 0x25, 1, 0x09, 0];
        let second_roster = [0xb2, 3, 0x61, 5, 5, 0x81, 3, 0, 0x13, 3];
        for frame in [
            first_roster.as_slice(),
            &face,
            &multi,
            &face,
            &second_roster,
            &face,
        ] {
            bytes.extend(frame);
        }
        let slots = shell_slots(payload(&bytes, &root_frame).expect("valid fixture sheet group"))
            .expect("valid fixture sheet group");
        let alloc = Allocations::read(&bytes, start, None);
        assert_eq!(
            alloc.faces(&bytes, &slots, false),
            Some(vec![(0, 1, false), (0, 3, true), (4, 5, true)])
        );
        let backward = AllocationReference {
            value: 3,
            encoding: AllocationReferenceEncoding::WidthCoded,
        };
        assert_eq!(alloc.resolve(3, backward, false), Some(1));
        bytes.extend(face);
        let alloc = Allocations::read(&bytes, start, None);
        assert!(alloc.faces(&bytes, &slots, false).is_none());
        assert_eq!(
            alloc.faces(&bytes, &slots, true),
            Some(vec![(0, 1, false), (0, 3, true), (4, 5, true)])
        );
        bytes[start + 11] = 0x0b;
        assert!(alloc.faces(&bytes, &slots, false).is_none());
    }

    #[test]
    fn bounds_trailer_accepts_compact_and_width_coded_suffixes_and_resolves_multi_slot_targets() {
        let mut trailer_1 = vec![0x05, 0x01];
        for bound in [0.0_f32, 1.0, 0.0, 1.0, 0.0, 1.0] {
            trailer_1.extend(bound.to_le_bytes());
        }
        trailer_1.push(0x01);
        assert_eq!(bounds_trailer(&trailer_1, 1), Some(&[0x01][..]));

        let mut trailer_2 = trailer_1[..trailer_1.len() - 1].to_vec();
        trailer_2.extend([0xd4, 0x60]);
        assert_eq!(bounds_trailer(&trailer_2, 1), Some(&[0xd4, 0x60][..]));

        let mut bytes = vec![0xb2, 0x03, 0x62, 0x01, 0x05, 0x00];
        bytes.extend([0xb2, 0x03, 0x5e, 0x01, 0x09, 0x00]); // width = 2 (slots 1..3)
        let alloc = Allocations::read(&bytes, 0, Some(bytes.len()));
        let end_slot_ref = AllocationReference {
            value: 1,
            encoding: AllocationReferenceEncoding::OwnedChild,
        };
        assert_eq!(alloc.resolve(0, end_slot_ref, false), None);
        assert_eq!(alloc.resolve_or_end(0, end_slot_ref, false), Some(1));
    }

    #[test]
    fn an_uncompressed_group_trailer_ends_in_any_writer_build_word() {
        let mut trailer = 1_u32.to_le_bytes().to_vec();
        trailer.push(0);
        for build in [[0xea, 0x0f], [0x81, 0x10], [0xff, 0xff]] {
            let bytes = [trailer.as_slice(), &build].concat();
            assert_eq!(uncompressed_bounds_trailer(&bytes, 1), Some(&build[..]));
            assert_eq!(uncompressed_bounds_trailer(&bytes, 2), None);
        }
        assert_eq!(uncompressed_bounds_trailer(&trailer, 1), None);
        trailer.extend([0x81, 0x10, 0x00]);
        assert_eq!(uncompressed_bounds_trailer(&trailer, 1), None);
    }

    #[test]
    fn an_uncompressed_backward_group_names_a_preceding_sheet() {
        let mut bytes = vec![0xb2, 3, 0x5f, 0, 5];
        bytes.extend([0xb2, 3, 0x61, 5, 5, 0x81, 0x05, 0x13, 0xff, 0xff]);
        let group_at = bytes.len();
        bytes.extend([
            0xb2, 0x13, 0x5b, 9, 5, 0x81, 0x05, 1, 0, 0, 0, 0, 0x81, 0x10,
        ]);
        let following = bytes.len();
        bytes.extend([0xb2, 3, 0x5f, 0, 5]);
        let group =
            parse_consolidated_record(&bytes, group_at, bytes.len()).expect("backward group");
        assert!(backward_root(&group, &bytes));
        for end in [following, bytes.len()] {
            let alloc = Allocations::read(&bytes, 0, Some(end));
            assert_eq!(
                alloc.backward_faces(&bytes, &group),
                Some(vec![(1, 0, true)])
            );
        }
    }

    #[test]
    fn a_word_after_the_header_token_is_no_part_of_the_allocation_number() {
        let mut bytes = vec![0xb2, 3, 0x5f, 0, 5];
        bytes.extend([0xb4, 0x0b, 0x5e, 1, 0x09, 0x70, 0x70, 0x21]);
        bytes.extend([0xb5, 0x0b, 0x5e, 1, 0x04, 3, 0x70, 0x70, 0x21]);
        bytes.extend([0xb2, 3, 0x5f, 0, 5]);
        let alloc = Allocations::read(&bytes, 0, Some(bytes.len()));
        assert_eq!(alloc.starts, [0, 1, 3, 6]);
        assert_eq!(alloc.limit, 7);
        for frame in &alloc.records[1..3] {
            assert_eq!(frame.flag(), Flag::Flag03);
            assert_eq!(payload(&bytes, frame), Some(&[0x21][..]));
        }
        assert!(parse_consolidated_record(&bytes, 5, bytes.len()).is_none());
    }

    #[test]
    fn a_sheet_roster_that_omits_slot_zero_names_the_ends_of_its_members() {
        let mut bytes = vec![
            0xb2, 0x13, 0x5b, 9, 5, 0x81, 0x03, 1, 0, 0, 0, 0, 0xea, 0x0f,
        ];
        bytes.extend([0xa5, 3, 0x61, 12, 0, 0, 0, 5]);
        bytes.extend([0x18, 2, 0, 0x0a, 1, 0, 0x0a, 2, 0, 0x23, 0xff, 0xff]);
        for _ in 0..3 {
            bytes.extend([0xb2, 3, 0x5f, 0, 5]);
        }
        let group = parse_consolidated_record(&bytes, 0, bytes.len()).expect("forward group");
        let alloc = Allocations::read(&bytes, 0, Some(bytes.len()));
        let sheet = payload(&bytes, &alloc.records[1]).expect("sheet payload");
        assert!(names_member_ends(sheet, Family::A));
        assert_eq!(
            alloc.mixed_faces(&bytes, &group),
            Some(vec![(1, 3, false), (1, 4, true)])
        );
    }

    #[test]
    fn uncompressed_group_traverses_lump_container_roster_and_end_anchored_faces() {
        let mut bytes = vec![0xb2, 0x13, 0x5b, 33, 5, 0x81, 0x03];
        bytes.extend(1_u32.to_le_bytes());
        bytes.push(1);
        bytes.extend([0_u8; 24]);
        bytes.extend([0xff, 0xff]);
        let group = parse_consolidated_record(&bytes, 0, bytes.len()).expect("group");
        let start = bytes.len();
        // 0x65 lump -> 0x60 container -> 0x61 roster (uncompressed ff ff trailer) -> 0x5f face
        let mut lump = vec![0xb2, 3, 0x65, 8, 5, 0x81, 0x03];
        lump.extend(1_u32.to_le_bytes());
        lump.extend([0x03, 0x00]);
        let container = [0xb2, 3, 0x60, 2, 5, 0x81, 0x03];
        let roster_frame = [0xb2, 3, 0x61, 5, 5, 0x81, 0x03, 0x11, 0xff, 0xff];
        let face = [0xb2, 3, 0x5f, 4, 5, 0x82, 0x07, 0x03, 0x05];
        for frame in [lump.as_slice(), &container, &roster_frame, &face] {
            bytes.extend(frame);
        }
        assert!(root(&group, &bytes));
        assert!(is_uncompressed_group(
            payload(&bytes, &group).expect("payload")
        ));
        let slots = shell_slots(payload(&bytes, &group).expect("payload")).expect("slots");
        let alloc = Allocations::read(&bytes, start, Some(bytes.len()));
        assert_eq!(alloc.faces(&bytes, &slots, false), Some(vec![(2, 3, true)]));
    }

    #[test]
    fn lump_containers_share_region_for_cavity_shells_and_separate_distinct_lumps() {
        let mut bytes = vec![0xb2, 0x13, 0x5b, 33, 5, 0x81, 0x03];
        bytes.extend(1_u32.to_le_bytes());
        bytes.push(1);
        bytes.extend([0_u8; 24]);
        bytes.extend([0xff, 0xff]);
        let group = parse_consolidated_record(&bytes, 0, bytes.len()).expect("group");
        // 0x65 lump referencing two 0x60 containers:
        //   container 0 -> roster 0 (outer shell) + roster 1 (cavity shell)
        //   container 1 -> roster 2 (disjoint lump shell)
        let mut lump = vec![0xb2, 3, 0x65, 9, 5, 0x82, 0x03, 0x17];
        lump.extend(2_u32.to_le_bytes());
        lump.extend([0x03, 0x00]);
        let mut c0 = vec![0xb2, 3, 0x60, 3, 5, 0x82, 0x03, 0x0b];
        let mut r0 = vec![0xb2, 3, 0x61, 5, 5, 0x81, 0x03, 0x11, 0xff, 0xff];
        let f0 = [0xb2, 3, 0x5f, 4, 5, 0x82, 0x07, 0x03, 0x05];
        let mut r1 = vec![0xb2, 3, 0x61, 5, 5, 0x81, 0x03, 0x11, 0xff, 0xff];
        let f1 = [0xb2, 3, 0x5f, 4, 5, 0x82, 0x07, 0x03, 0x05];
        let mut c1 = vec![0xb2, 3, 0x60, 2, 5, 0x81, 0x03];
        let mut r2 = vec![0xb2, 3, 0x61, 5, 5, 0x81, 0x03, 0x11, 0xff, 0xff];
        let f2 = [0xb2, 3, 0x5f, 4, 5, 0x82, 0x07, 0x03, 0x05];
        // Note: each record has header weight 1, so record indices:
        // 0: group, 1: lump, 2: c0, 3: r0, 4: f0, 5: r1, 6: f1, 7: c1, 8: r2, 9: f2
        // lump children: 0 -> c0 (+1 => 0x03), 5 -> c1 (+6 => 0x17)
        lump[6] = 0x03;
        lump[7] = 0x17;
        // c0 children: 0 -> r0 (+1 => 0x03), 2 -> r1 (+3 => 0x0b)
        c0[6] = 0x03;
        c0[7] = 0x0b;
        // c1 child: 0 -> r2 (+1 => 0x03)
        c1[6] = 0x03;
        let _ = (&mut r0, &mut r1, &mut r2);
        for frame in [lump.as_slice(), &c0, &r0, &f0, &r1, &f1, &c1, &r2, &f2] {
            bytes.extend(frame);
        }
        let alloc = Allocations::read(&bytes, 0, Some(bytes.len()));
        let GroupFaces { faces, containers } = alloc
            .faces_and_containers_from_group(&bytes, &group, false)
            .expect("lump containers resolve");
        assert_eq!(faces, vec![(3, 4, true), (5, 6, true), (8, 9, true)]);
        assert_eq!(containers.get(&3), Some(&(2, 0)));
        assert_eq!(containers.get(&5), Some(&(2, 1)));
        assert_eq!(containers.get(&8), Some(&(7, 0)));
    }

    #[test]
    fn failed_selected_wire_root_increments_unresolved_selected_groups() {
        let mut bytes = Vec::new();
        // Selected non-sheet 0x5b/13 wire root whose payload has no valid wire slots.
        let wire_start = bytes.len();
        bytes.extend([0xb2, 0x13, 0x5b, 2, 5, 0x80, 0x00]);
        let wire_end = bytes.len();
        let data = bytes.clone();
        let extents = vec![vec![crate::wire::records::SourceExtent::within(
            &data,
            0,
            data.len(),
        )
        .expect("extent")]];
        let records = crate::wire::records::consolidated_records_in_sources(&data, &extents)
            .expect("records");
        let selection = crate::container::body_selection::BodySelection {
            source: 0,
            allocation_ends: vec![wire_end],
        };
        let mut ir = CadIr::empty();
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let sheets = crate::test_support::with_service_context(|ctx| {
            patches(
                ctx,
                &ir,
                &super::super::Stream {
                    data: &data,
                    sources: &extents,
                    records: &records,
                    selection: Some(&selection),
                },
                &BTreeMap::new(),
                &mut refusal,
            )
        })
        .expect("sheets scan");
        let _ = (wire_start, &mut ir);
        assert_eq!(sheets.selected_wire_count, 0);
        assert_eq!(sheets.unresolved_selected_groups, 1);
    }

    #[test]
    fn omitted_valid_consolidated_body_root_charges_unselected_bodies_retained() {
        use crate::layout::surface_terminal_span_tail as layout;

        fn b5_group(reference: u8) -> Vec<u8> {
            let mut payload = vec![0x81, reference, 5, 1];
            for value in [-1.0_f32, 1.0, -1.0, 1.0, -1.0, 1.0] {
                payload.extend(value.to_le_bytes());
            }
            payload.push(3);
            let mut bytes = vec![
                0xb2,
                0x13,
                0x5b,
                u8::try_from(payload.len()).expect("short root"),
                5,
            ];
            bytes.extend(payload);
            bytes
        }

        let mut tail = crate::test_support::test_a5a8::a5_surface_tail();
        tail[layout::PARAMETERS + 8..layout::PARAMETERS + 16]
            .copy_from_slice(&2.0_f64.to_le_bytes());
        let mut a5_record = crate::test_support::test_a5a8::a5_surface_stream_with_tail(&tail);
        a5_record[7] = 0x05;

        let mut data = Vec::new();
        let add_sheet_unit = |bytes: &mut Vec<u8>| {
            bytes.extend_from_slice(&a5_record);
            bytes.extend([0xb2, 0x03, 0x5f, 4, 0x05, 0x82, 0x05, 0x03, 0x05]);
            bytes.extend([0xb2, 0x03, 0x61, 5, 0x05, 0x81, 0x05, 0x00, 0x13, 0x03]);
            bytes.extend(b5_group(0x05));
        };
        add_sheet_unit(&mut data);
        add_sheet_unit(&mut data);

        let extents = vec![vec![crate::wire::records::SourceExtent::within(
            &data,
            0,
            data.len(),
        )
        .expect("extent")]];
        let records = crate::wire::records::consolidated_records_in_sources(&data, &extents)
            .expect("records");
        let selection = crate::container::body_selection::BodySelection {
            source: 0,
            allocation_ends: vec![4],
        };
        let ir = CadIr::empty();
        let mut refusal = crate::nurbs::LaneRefusals::new();
        crate::test_support::with_service_context(|ctx| {
            patches(
                ctx,
                &ir,
                &super::super::Stream {
                    data: &data,
                    sources: &extents,
                    records: &records,
                    selection: Some(&selection),
                },
                &BTreeMap::new(),
                &mut refusal,
            )
        })
        .expect("sheets scan");
        let notes = refusal.take_notes();
        let note = notes
            .iter()
            .find(|note| {
                note.code == crate::loss::CatiaLossCode::TopologyUnselectedBodiesRetained.kind()
            })
            .expect("expected unselected bodies loss note");
        assert_eq!(note.count, Some(1));
        assert!(note.message.contains("earlier state or a hidden body"));
        assert!(note.message.starts_with("1 "));
    }
}
