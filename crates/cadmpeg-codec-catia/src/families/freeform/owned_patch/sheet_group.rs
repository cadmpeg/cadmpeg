// SPDX-License-Identifier: Apache-2.0
//! Allocation-scoped sheet groups and their packed face rosters.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod endpoint_sites;
mod face_passes;
pub(in crate::families::freeform) mod shown_wires;
mod witnesses;

pub(super) use self::face_passes::{ROLLING_BOUNDARY_RETRY_PRIORITY, VERTEX_RETRY_PRIORITY};

use std::cell::RefCell;
use std::collections::{btree_map::Entry, BTreeMap, BTreeSet};
use std::rc::Rc;

use crate::families::b2::records::is_group_separator;
use crate::wire::bytes::{
    allocation_reference, leading_count, AllocationReference, AllocationReferenceEncoding,
};
use crate::wire::records::{
    parse_consolidated_allocation_record, ConsolidatedFamily as Family,
    ConsolidatedFrameFlag as Flag, ConsolidatedRecord, LogicalExtents,
};
use cadmpeg_core::decode::View;

use self::face_passes::FacePasses;
use super::super::standard_carriers::u32_nurbs_surface;
use super::roster::{
    allocation_width, legacy_body, payload, roster_tail, sheet_references, wide_roster, BodyRoots,
    Member, SheetMembers, ROSTER_SOURCE,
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

pub(super) fn root(record: &ConsolidatedRecord, bytes: &[u8]) -> bool {
    root_with_header(record, bytes, allocation_width(record).is_some())
}

fn identity_root(record: &ConsolidatedRecord, bytes: &[u8]) -> bool {
    root_with_header(record, bytes, identity_token(record).is_some())
}

fn root_with_header(record: &ConsolidatedRecord, bytes: &[u8], header_ok: bool) -> bool {
    if record.family() != Family::B || !record.is_body_group() || !header_ok {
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
            .and_then(|p| sheet_references(p, 3).or_else(|| sheet_references(p, 1)))
            .is_some()
}

pub(super) fn backward_root(record: &ConsolidatedRecord, bytes: &[u8]) -> bool {
    backward_root_with_header(record, bytes, allocation_width(record).is_some())
}

fn distant_root(record: &ConsolidatedRecord, bytes: &[u8]) -> bool {
    record.family() == Family::B
        && record.is_body_group()
        && allocation_width(record).is_some()
        && payload(bytes, record)
            .and_then(|body| domain_slots(body, false))
            .is_some_and(|slots| !slots.is_empty())
}

fn is_sheet_frame(frame: &ConsolidatedRecord) -> bool {
    matches!(frame.family(), Family::A | Family::B)
        && frame.class() == 0x61
        && frame.flag() == Flag::Flag03
}

/// A compressed class-`65` lump: a counted vector of shell allocation
/// references followed by `[4 * count + 1, 0x0d]`.
fn compressed_lump(bytes: &[u8]) -> Option<Vec<AllocationReference>> {
    let (refs, at) = counted_allocation_references(bytes)?;
    let count = u8::try_from(refs.len()).ok()?;
    let marker = count.checked_mul(4)?.checked_add(1)?;
    (bytes.get(at..)? == [marker, 0x0d]).then_some(refs)
}

fn is_compressed_lump(frame: &ConsolidatedRecord, bytes: &[u8]) -> bool {
    frame.family() == Family::B
        && frame.class() == 0x65
        && frame.flag() == Flag::Flag03
        && payload(bytes, frame).and_then(compressed_lump).is_some()
}

/// Resolve the `(shell_index, controls)` sheets referenced by `target`.
/// A compressed class-`65` lump names class-`60` shells, each naming class-`61`
/// sheets (`Family::A` or `Family::B`) with control nibble `1` or `8`. Any
/// other target is a direct class-`61` sheet with control nibble `3`.
fn resolve_lump_sheets(
    records: &[ConsolidatedRecord],
    bytes: &[u8],
    target: usize,
    resolve_end: impl Fn(usize, AllocationReference) -> Option<usize>,
) -> Option<Vec<(usize, &'static [u8])>> {
    let frame = records.get(target)?;
    if frame.family() == Family::B && frame.class() == 0x65 && frame.flag() == Flag::Flag03 {
        let lump_refs = compressed_lump(payload(bytes, frame)?)?;
        let mut sheets = Vec::new();
        for lump_ref in lump_refs {
            let shell_idx = resolve_end(target, lump_ref)?;
            let shell_frame = records.get(shell_idx)?;
            if shell_frame.family() != Family::B
                || shell_frame.class() != 0x60
                || shell_frame.flag() != Flag::Flag03
            {
                return None;
            }
            let sheet_refs = shell_container(payload(bytes, shell_frame)?)?;
            for sheet_ref in sheet_refs {
                let sheet_idx = resolve_end(shell_idx, sheet_ref)?;
                if !is_sheet_frame(records.get(sheet_idx)?) {
                    return None;
                }
                sheets.push((sheet_idx, &[1_u8, 8_u8][..]));
            }
        }
        return (!sheets.is_empty()).then_some(sheets);
    }
    is_sheet_frame(frame).then(|| vec![(target, &[3_u8][..])])
}

fn is_sheet_face(frame: &ConsolidatedRecord) -> bool {
    matches!(frame.family(), Family::A | Family::B)
        && frame.class() == 0x5f
        && frame.flag() == Flag::Flag03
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
        let next_sum = if in_seg
            && index.checked_sub(1).is_some_and(|prev| {
                crate::wire::records::records_are_contiguous(&records[prev..=index])
            }) {
            cur_sum.checked_add(width)
        } else {
            None
        };
        if let Some(sum) = next_sum {
            cur_sum = sum;
        } else {
            if in_seg {
                seg_end.push(index);
            }
            seg_start.push(index);
            cur_sum = width;
            in_seg = true;
        }
        let Some(seg) = seg_start.len().checked_sub(1) else {
            return false;
        };
        seg_id.push(seg);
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
        let base = prefix_after[first].checked_sub(first_width)?;
        let offset = prefix_after[first..seg_end[seg]]
            .partition_point(|&sum| sum.checked_sub(base).is_some_and(|diff| diff <= end));
        first.checked_add(offset.checked_sub(1)?)
    };
    let is_axis_group =
        |group_index: usize| shown_wires::axis_system_carrier_start(records, group_index).is_some();
    let resolve_end_target = |origin: usize, reference: AllocationReference| -> Option<usize> {
        let value = usize::try_from(reference.value).ok()?;
        match reference.encoding {
            AllocationReferenceEncoding::BackwardDistance
            | AllocationReferenceEncoding::WidthCoded
                if value != 0 =>
            {
                let prev = origin.checked_sub(1)?;
                if widths[origin].is_none()
                    || !crate::wire::records::records_are_contiguous(&records[prev..=origin])
                {
                    return None;
                }
                let seg = seg_id[origin];
                let total = prefix_after[origin];
                let start = seg_start[seg];
                if value == total {
                    let prev_start = start.checked_sub(1)?;
                    return crate::wire::records::records_are_contiguous(
                        &records[prev_start..=start],
                    )
                    .then_some(prev_start);
                }
                let want = total.checked_sub(value)?;
                prefix_after[start..origin]
                    .binary_search(&want)
                    .ok()
                    .and_then(|offset| start.checked_add(offset))
            }
            AllocationReferenceEncoding::OwnedChild
            | AllocationReferenceEncoding::TaggedU8
            | AllocationReferenceEncoding::TaggedU16
            | AllocationReferenceEncoding::TaggedU24 => forward_target(origin, value),
            _ => None,
        }
    };
    let resolve_face = |shell_index: usize, reference: AllocationReference| -> bool {
        resolve_end_target(shell_index, reference)
            .is_some_and(|index| is_sheet_face(&records[index]))
    };
    for (group_index, record) in records.iter().enumerate() {
        if !distant_root(record, bytes) || is_axis_group(group_index) {
            continue;
        }
        let Some(slots) = payload(bytes, record).and_then(|body| domain_slots(body, false)) else {
            continue;
        };
        let require_compressed_lump = slots.len() != 1 || slots[0] == 0;
        let mut all_valid = true;
        let mut any_sheet = false;
        for slot in slots {
            let Some(target_index) = forward_target(group_index, slot) else {
                all_valid = false;
                break;
            };
            if require_compressed_lump && !is_compressed_lump(&records[target_index], bytes) {
                all_valid = false;
                break;
            }
            let Some(sheets) =
                resolve_lump_sheets(records, bytes, target_index, resolve_end_target)
            else {
                all_valid = false;
                break;
            };
            for (shell_index, controls) in sheets {
                let shell_frame = &records[shell_index];
                let refs = payload(bytes, shell_frame).and_then(|body| {
                    controls
                        .iter()
                        .find_map(|&control| sheet_references(body, control))
                });
                let Some((references, _)) = refs else {
                    all_valid = false;
                    break;
                };
                if references.is_empty()
                    || !references
                        .into_iter()
                        .all(|reference| resolve_face(shell_index, reference))
                {
                    all_valid = false;
                    break;
                }
                any_sheet = true;
            }
            if !all_valid {
                break;
            }
        }
        if all_valid && any_sheet {
            return true;
        }
    }
    false
}

fn identity_backward_root(record: &ConsolidatedRecord, bytes: &[u8]) -> bool {
    backward_root_with_header(record, bytes, identity_token(record).is_some())
}

fn backward_root_with_header(record: &ConsolidatedRecord, bytes: &[u8], header_ok: bool) -> bool {
    record.family() == Family::B
        && record.is_body_group()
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
    let (count, mut at) = leading_count(bytes)?;
    let count_u8 = u8::try_from(count).ok()?;
    let slots = increasing_slots(bytes, count, &mut at, require_zero_start)?;
    group_trailer(bytes.get(at..)?, count_u8)?;
    Some(slots)
}

fn is_uncompressed_group(bytes: &[u8]) -> bool {
    let Some((count, mut at)) = leading_count(bytes) else {
        return false;
    };
    let Ok(count_u8) = u8::try_from(count) else {
        return false;
    };
    if increasing_slots(bytes, count, &mut at, true).is_none() {
        return false;
    }
    bytes
        .get(at..)
        .and_then(|tail| uncompressed_bounds_trailer(tail, count_u8))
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
    let (refs, at) = counted_allocation_references(bytes)?;
    let mut tail = View::over_retained(bytes.get(at..)?);
    if tail.u32_le()? != u32::try_from(refs.len()).ok()? || tail.take(2)? != [0x03, 0x00] {
        return None;
    }
    tail.is_empty().then_some(refs)
}

fn shell_container(bytes: &[u8]) -> Option<Vec<AllocationReference>> {
    let (refs, at) = counted_allocation_references(bytes)?;
    (at == bytes.len()).then_some(refs)
}

fn counted_allocation_references(bytes: &[u8]) -> Option<(Vec<AllocationReference>, usize)> {
    let (count, mut at) = leading_count(bytes)?;
    let refs = (0..count)
        .map(|_| allocation_reference(bytes, &mut at))
        .collect::<Option<Vec<_>>>()?;
    Some((refs, at))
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
    if (*bytes.first()?, family) == (0x18, Family::A) {
        return wide_roster(bytes, 3);
    }
    let (count, mut at) = leading_count(bytes)?;
    let slots = increasing_slots(bytes, count, &mut at, false)?;
    let tail = bytes.get(at..)?;
    let bits = roster_tail(tail, count)?;
    let word_terminal = tail.ends_with(&[0xff, 0xff]) || tail.ends_with(&[0x00, 0x00]);
    (word_terminal || bits[0] & 0x0f == 3).then_some((slots, bits))
}

/// Whether a class-`61` sheet states a member before itself, or states slots
/// that the forward roster grammar does not admit.
fn names_member_ends(bytes: &[u8], family: Family) -> bool {
    sheet_references(bytes, 3).is_some_and(|(references, _)| {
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
    end_index: BTreeMap<usize, Option<usize>>,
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
                    .and_then(|delta| limit.checked_add_signed(isize::try_from(delta).ok()?)),
                Journal::Identity => identity_token(&frame).filter(|&token| token > limit),
            }) else {
                break;
            };
            position = frame.source_range().end;
            starts.push(limit);
            cadmpeg_core::decode::insert_unique(&mut end_index, next, records.len());
            records.push(frame);
            limit = next;
        }
        Self {
            starts,
            end_index,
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
        self.end_index.get(&end).copied().flatten()
    }

    fn after(&self, index: usize) -> usize {
        index
            .checked_add(1)
            .and_then(|next| self.starts.get(next))
            .copied()
            .unwrap_or(self.limit)
    }

    fn index_of(&self, group: &ConsolidatedRecord) -> Option<usize> {
        let start = group.source_range().start;
        self.records
            .binary_search_by_key(&start, |record| record.source_range().start)
            .ok()
    }

    fn faces_and_containers_from_group(
        &self,
        bytes: &[u8],
        group: &ConsolidatedRecord,
        governing: bool,
    ) -> Option<GroupFaces> {
        let group_index = self.index_of(group)?;
        let shells = payload(bytes, &self.records[group_index]).and_then(shell_slots)?;
        let base = self.after(group_index);
        let group_limit = self
            .records
            .iter()
            .enumerate()
            .skip(group_index.checked_add(1)?)
            .find(|(_, frame)| {
                (frame.family() == Family::B && frame.is_body_group())
                    || is_group_separator(bytes, frame)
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
                for lump_ref in lump_refs {
                    let container = self.resolve(shell, lump_ref, false)?;
                    let cframe = &self.records[container];
                    if cframe.class() != 0x60 || cframe.flag() != Flag::Flag03 {
                        return None;
                    }
                    let shell_refs = shell_container(payload(bytes, cframe)?)?;
                    for (shell_order, shell_ref) in shell_refs.into_iter().enumerate() {
                        let sheet = self.resolve(container, shell_ref, false)?;
                        containers.entry(sheet).or_insert((container, shell_order));
                        self.end_anchored_faces(bytes, sheet, &[1, 3], &mut output)?;
                    }
                }
                continue;
            }
            if frame.class() != 0x61 || frame.flag() != Flag::Flag03 {
                return None;
            }
            let (members, bits) = roster(payload(bytes, frame)?, frame.family())?;
            let first = self.after(shell);
            let end = s
                .checked_add(1)
                .and_then(|next| shells.get(next))
                .and_then(|&next| base.checked_add(next))
                .unwrap_or(group_limit);
            let end_index = self.starts.partition_point(|&start| start < end);
            if !governing
                && self
                    .records
                    .get(shell.checked_add(1)?..end_index)?
                    .iter()
                    .filter(|f| f.class() == 0x5f)
                    .count()
                    != members.len()
            {
                return None;
            }
            let mut seen = BTreeSet::new();
            for (index, member) in members.into_iter().enumerate() {
                let slot = first.checked_add(member)?;
                if slot >= end {
                    return None;
                }
                let face = self.starts.binary_search(&slot).ok()?;
                if self.after(face).checked_sub(slot)? != 1 {
                    return None;
                }
                output.push(self.sheet_member(shell, face, bits, index, &mut seen)?);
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
        let index = self.index_of(group)?;
        let distance = backward_shell_distance(payload(bytes, &self.records[index])?)?;
        let target = self.backward_target(index, distance)?;
        self.single_sheet_faces(bytes, target)
    }

    fn single_sheet_faces(&self, bytes: &[u8], target: usize) -> Option<Vec<(usize, usize, bool)>> {
        let sheets = resolve_lump_sheets(&self.records, bytes, target, |origin, reference| {
            self.resolve(origin, reference, true)
        })?;
        let mut output = Vec::new();
        for (shell, controls) in sheets {
            self.end_anchored_faces(bytes, shell, controls, &mut output)?;
        }
        Some(output)
    }

    fn mixed_faces(
        &self,
        bytes: &[u8],
        group: &ConsolidatedRecord,
    ) -> Option<Vec<(usize, usize, bool)>> {
        let group_index = self.index_of(group)?;
        let slots = payload(bytes, &self.records[group_index]).and_then(shell_slots)?;
        let mut output = Vec::new();
        for slot in slots {
            let shell = self
                .starts
                .binary_search(&self.after(group_index).checked_add(slot)?)
                .ok()?;
            let frame = &self.records[shell];
            if !names_member_ends(payload(bytes, frame)?, frame.family()) {
                return None;
            }
            self.end_anchored_faces(bytes, shell, &[3], &mut output)?;
        }
        Some(output)
    }

    fn distant_faces(
        &self,
        bytes: &[u8],
        group: &ConsolidatedRecord,
    ) -> Option<Vec<(usize, usize, bool)>> {
        let group_index = self.index_of(group)?;
        let slots = domain_slots(payload(bytes, &self.records[group_index])?, false)?;
        if slots.is_empty() {
            return None;
        }
        let require_compressed_lump = slots.len() != 1 || slots[0] == 0;
        let mut output = Vec::new();
        for slot in slots {
            let end = self.after(group_index).checked_add(slot)?.checked_add(1)?;
            let target = self.ending_before(end)?;
            if require_compressed_lump && !is_compressed_lump(&self.records[target], bytes) {
                return None;
            }
            output.extend(self.single_sheet_faces(bytes, target)?);
        }
        let faces = output.iter().map(|&(_, face, _)| face).collect::<Vec<_>>();
        (!output.is_empty() && !shown_wires::is_axis_system(self, bytes, group_index, &faces))
            .then_some(output)
    }

    /// Append the faces of a class-`61` sheet whose references name the ends of
    /// their targets.
    fn end_anchored_faces(
        &self,
        bytes: &[u8],
        shell: usize,
        controls: &[u8],
        output: &mut Vec<(usize, usize, bool)>,
    ) -> Option<()> {
        let frame = self.records.get(shell)?;
        if frame.class() != 0x61 || frame.flag() != Flag::Flag03 {
            return None;
        }
        let body = payload(bytes, frame)?;
        let (references, bits) = controls
            .iter()
            .find_map(|&control| sheet_references(body, control))?;
        let mut seen = BTreeSet::new();
        for (index, reference) in references.into_iter().enumerate() {
            let face = self.resolve(shell, reference, true)?;
            output.push(self.sheet_member(shell, face, bits, index, &mut seen)?);
        }
        Some(())
    }

    /// Entry `index` of a class-`61` roster: its shell, its face, and the member
    /// bit that opposes the face to its carrier. One roster names a face once;
    /// another roster can name the same face with its own member bit.
    fn sheet_member(
        &self,
        shell: usize,
        face: usize,
        bits: &[u8],
        index: usize,
        seen: &mut BTreeSet<usize>,
    ) -> Option<(usize, usize, bool)> {
        if !is_sheet_face(&self.records[face]) || !seen.insert(face) {
            return None;
        }
        let bit = index.checked_add(4)?;
        let byte = *bits.get(bit.checked_div(8)?)?;
        let mask = 1_u8.checked_shl(u32::try_from(bit.checked_rem(8)?).ok()?)?;
        Some((shell, face, (byte & mask) != 0))
    }
}

pub(super) struct SelectedGroups {
    pub(super) source: usize,
    groups: BTreeSet<usize>,
    allocation: Rc<Allocations>,
    pub(super) legacy_bodies: BTreeSet<super::roster::RecordKey>,
    legacy_roots: BodyRoots,
    pub(super) all_hidden: bool,
}

#[derive(Default)]
pub(super) struct Sheets {
    pub(super) patches: Vec<Patch>,
    pub(super) wires: Vec<super::wire_body::WireBody>,
    pub(super) members: SheetMembers,
    pub(super) selection: Option<SelectedGroups>,
    pub(super) roots: BodyRoots,
    pub(super) containers: BTreeMap<(usize, usize), (usize, usize)>,
    pub(super) tags: BTreeMap<(usize, usize), u32>,
    pub(super) selected_face_count: usize,
    pub(super) listed_faces: Vec<usize>,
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
            frame.is_body_group().then_some(index)
        })
        .collect()
}

fn selected_groups(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    extents: &LogicalExtents,
    records: &[ConsolidatedRecord],
    selection: &crate::container::body_selection::BodySelection,
) -> Result<Option<SelectedGroups>, cadmpeg_core::CodecError> {
    let bytes = extents.read(ctx, data, ROSTER_SOURCE)?;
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
    extents: &LogicalExtents,
    selection: &crate::container::body_selection::BodySelection,
    allocation_starts: &[usize],
) -> Option<SelectedGroups> {
    if selection.allocation_ends.is_empty() {
        return None;
    }
    let mut by_token = BTreeMap::new();
    for &start in allocation_starts {
        let Some(frame) = parse_consolidated_allocation_record(bytes, start, bytes.len()) else {
            continue;
        };
        if !frame.is_body_group() {
            continue;
        }
        let Some(token) = identity_token(&frame) else {
            continue;
        };
        cadmpeg_core::decode::insert_unique(&mut by_token, token, start);
    }
    let mut groups = BTreeSet::new();
    let mut indices = Vec::new();
    for &end in &selection.allocation_ends {
        let start = (*by_token.get(&end)?)?;
        groups.insert(start);
        indices.push(start);
    }
    let journal_start = allocation_starts.first().copied().unwrap_or(0);
    let alloc =
        Allocations::read_journal(bytes, journal_start, Some(bytes.len()), Journal::Identity);
    let indices = indices.into_iter().filter_map(|start| {
        alloc
            .records
            .iter()
            .position(|record| record.source_range().start == start)
    });
    let (legacy_bodies, legacy_roots) =
        legacy_bodies(bytes, extents, selection.source, &alloc.records, indices);
    Some(SelectedGroups {
        source: selection.source,
        groups,
        allocation: Rc::new(alloc),
        legacy_bodies,
        legacy_roots,
        all_hidden: false,
    })
}

fn legacy_bodies(
    bytes: &[u8],
    extents: &LogicalExtents,
    source: usize,
    records: &[ConsolidatedRecord],
    groups: impl IntoIterator<Item = usize>,
) -> (BTreeSet<(usize, usize)>, BodyRoots) {
    let mut bodies = BTreeSet::new();
    let mut roots = BodyRoots::new();
    for group in groups {
        let shells = payload(bytes, &records[group]).and_then(shell_slots);
        let (Some(run_start), Some(run_end)) = (group.checked_add(1), group.checked_add(4)) else {
            continue;
        };
        let Some(run) = records.get(run_start..run_end) else {
            continue;
        };
        if shells.as_deref() != Some(&[0]) || !legacy_body(run, bytes) {
            continue;
        }
        let Some(body) = extents.physical(run[0].byte_offset()) else {
            continue;
        };
        bodies.insert((source, body));
        if let Some(root) = extents.physical(records[group].byte_offset()) {
            roots.entry((source, body)).or_default().insert(root);
        }
    }
    (bodies, roots)
}

fn allocation_record_starts(bytes: &[u8]) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut position = 0usize;
    while position < bytes.len() {
        if let Some(frame) = parse_consolidated_allocation_record(bytes, position, bytes.len()) {
            starts.push(position);
            position = frame.source_range().end;
        } else {
            let Some(next) = position.checked_add(1) else {
                break;
            };
            position = next;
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
    extents: &LogicalExtents,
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
        end = match alloc.records.last() {
            Some(r) => r.source_range().end,
            None => {
                let Some(next) = start.checked_add(1) else {
                    break;
                };
                next
            }
        };
        let Some(indices) = selected_indices(&alloc, &selection.allocation_ends) else {
            continue;
        };
        let groups = if selection.allocation_ends.is_empty() {
            alloc
                .records
                .iter()
                .filter(|frame| frame.family() == Family::B && frame.is_body_group())
                .map(|frame| frame.source_range().start)
                .collect::<BTreeSet<_>>()
        } else {
            indices
                .iter()
                .map(|&index| alloc.records[index].source_range().start)
                .collect::<BTreeSet<_>>()
        };
        let (legacy_bodies, legacy_roots) =
            legacy_bodies(bytes, extents, source, &alloc.records, indices);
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

/// How the selected bodies bear on the groups of one source.
#[derive(Clone, Copy)]
struct GroupScope<'s> {
    /// The selection, where it has groups in this source.
    selected: Option<&'s SelectedGroups>,
    journal: Journal,
}

impl<'s> GroupScope<'s> {
    fn of(selected: Option<&'s SelectedGroups>, source: usize) -> Self {
        let selected = selected.filter(|selected| selected.source == source);
        Self {
            selected,
            journal: selected.map_or(Journal::Compact, |s| s.allocation.journal),
        }
    }

    /// The selection, where it names the shown bodies.
    fn governing(&self) -> Option<&'s SelectedGroups> {
        self.selected.filter(|selected| !selected.all_hidden)
    }

    fn selects(&self, start: usize) -> bool {
        self.selected
            .is_some_and(|selected| selected.groups.contains(&start))
    }

    fn distant_faces(
        &self,
        bytes: &[u8],
        group: &ConsolidatedRecord,
    ) -> Option<Vec<(usize, usize, bool)>> {
        self.governing()?.allocation.distant_faces(bytes, group)
    }

    fn is_backward_root(&self, bytes: &[u8], group: &ConsolidatedRecord) -> bool {
        backward_root(group, bytes)
            || (self.journal == Journal::Identity && identity_backward_root(group, bytes))
    }

    fn is_root(&self, bytes: &[u8], group: &ConsolidatedRecord) -> bool {
        root(group, bytes)
            || (self.journal == Journal::Identity && identity_root(group, bytes))
            || self.is_backward_root(bytes, group)
    }
}

/// The allocation runs of each source, each read once.
struct RunCache<'a> {
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
    runs: BTreeMap<usize, Vec<(usize, usize)>>,
    allocations: BTreeMap<(usize, usize), Rc<Allocations>>,
}

impl<'a> RunCache<'a> {
    fn new(data: &'a [u8], records: &'a [ConsolidatedRecord]) -> Self {
        Self {
            data,
            records,
            runs: BTreeMap::new(),
            allocations: BTreeMap::new(),
        }
    }

    fn start(&mut self, bytes: &[u8], source: usize, journal: Journal, seed: usize) -> usize {
        let runs = self
            .runs
            .entry(source)
            .or_insert_with(|| journal_runs(bytes, self.records, source, journal));
        run_reaching(runs, seed)
    }

    fn reaching(
        &mut self,
        bytes: &[u8],
        source: usize,
        journal: Journal,
        seed: usize,
    ) -> Rc<Allocations> {
        let start = self.start(bytes, source, journal, seed);
        let read = || Allocations::read_journal(bytes, start, Some(bytes.len()), journal);
        let run = self.allocations.entry((source, start));
        Rc::clone(run.or_insert_with(|| Rc::new(read())))
    }

    /// The run up to the end of `group`, from the first record of the body
    /// before it.
    fn up_to(
        &mut self,
        bytes: &[u8],
        source: usize,
        journal: Journal,
        group: &ConsolidatedRecord,
    ) -> Allocations {
        let body = self.records.windows(3).find(|frames| {
            frames[0].source_index() == source
                && frames[0].source_range().start < group.source_range().start
                && legacy_body(frames, self.data)
        });
        let seed = body.map_or(group, |frames| &frames[0]);
        let start = self.start(bytes, source, journal, seed.source_range().start);
        Allocations::read_journal(bytes, start, Some(group.source_range().end), journal)
    }
}

/// The listed faces of one group, on the run that resolves their references.
struct GroupMembers {
    alloc: Rc<Allocations>,
    /// Whether other groups read the same run.
    shared_run: bool,
    faces: GroupFaces,
    end_anchored: bool,
}

fn group_members(
    runs: &mut RunCache<'_>,
    bytes: &[u8],
    source: usize,
    group: &ConsolidatedRecord,
    scope: GroupScope<'_>,
) -> Option<GroupMembers> {
    let governing = scope.governing();
    let listed = |faces| GroupFaces {
        faces,
        containers: BTreeMap::new(),
    };
    if let Some((selected, faces)) = governing.zip(scope.distant_faces(bytes, group)) {
        return Some(GroupMembers {
            alloc: Rc::clone(&selected.allocation),
            shared_run: true,
            faces: listed(faces),
            end_anchored: true,
        });
    }
    if scope.is_backward_root(bytes, group) {
        let alloc = match governing {
            Some(selected) => Rc::clone(&selected.allocation),
            None => Rc::new(runs.up_to(bytes, source, scope.journal, group)),
        };
        let faces = listed(alloc.backward_faces(bytes, group)?);
        return Some(GroupMembers {
            alloc,
            shared_run: governing.is_some(),
            faces,
            end_anchored: true,
        });
    }
    let alloc = match governing {
        Some(selected) => Rc::clone(&selected.allocation),
        None => runs.reaching(bytes, source, scope.journal, group.source_range().start),
    };
    if let Some(faces) = alloc.faces_and_containers_from_group(bytes, group, governing.is_some()) {
        return Some(GroupMembers {
            alloc,
            shared_run: true,
            faces,
            end_anchored: payload(bytes, group).is_some_and(is_uncompressed_group),
        });
    }
    let index = alloc.index_of(group)?;
    let sheet = alloc.records.get(index.checked_add(1)?)?;
    if sheet.class() != 0x61 || !names_member_ends(payload(bytes, sheet)?, sheet.family()) {
        return None;
    }
    let faces = listed(alloc.mixed_faces(bytes, group)?);
    Some(GroupMembers {
        alloc,
        shared_run: true,
        faces,
        end_anchored: true,
    })
}

/// The wire body of a selected group that lists no sheet.
fn group_wire(
    runs: &mut RunCache<'_>,
    bytes: &[u8],
    source: usize,
    (group, group_position): (&ConsolidatedRecord, usize),
    journal: Journal,
    extents: &LogicalExtents,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<super::wire_body::WireBody> {
    let slots = domain_slots(payload(bytes, group)?, false)?;
    let alloc = runs.reaching(bytes, source, journal, group.source_range().start);
    super::wire_body::decode_body(
        bytes,
        &alloc.records,
        super::wire_body::WireRoot {
            group_index: alloc.index_of(group)?,
            source,
            physical: group_position,
        },
        &slots,
        |index, reference, end_anchored| alloc.resolve(index, reference, end_anchored),
        |position| extents.physical(position),
        refusal,
    )
}

type TensorsByPosition = BTreeMap<usize, cadmpeg_ir::geometry::nurbs::NurbsSurface>;

/// The spline surfaces of the runs that no carrier holds yet, and what their
/// reading reports, by the position of the record.
#[derive(Default)]
struct RunTensors {
    by_run: BTreeMap<(usize, usize), Rc<TensorsByPosition>>,
    notes: BTreeMap<usize, Vec<cadmpeg_ir::report::loss::LossNote>>,
}

impl RunTensors {
    fn read(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        bytes: &[u8],
        run: Option<(usize, usize)>,
        alloc: &Allocations,
        missing: impl Fn(usize) -> bool,
        physical: impl Fn(usize) -> Option<usize>,
    ) -> Result<Rc<TensorsByPosition>, cadmpeg_core::CodecError> {
        if let Some(read) = run.and_then(|run| self.by_run.get(&run)) {
            return Ok(Rc::clone(read));
        }
        let mut decoded = BTreeMap::new();
        for frame in &alloc.records {
            let position = physical(frame.byte_offset()).filter(|&position| missing(position));
            let Some(position) = position else { continue };
            if !matches!(frame.family(), Family::A | Family::B) || frame.class() != 0x34 {
                continue;
            }
            let mut local = crate::nurbs::LaneRefusals::new();
            if frame.family() == Family::B {
                if let Some(surface) =
                    crate::families::a5a8::records::b2_packed_surface_from_record(
                        ctx, bytes, frame, &mut local,
                    )?
                {
                    decoded.insert(surface.pos, surface.geometry);
                }
            } else {
                for surface in crate::families::a5a8::records::a5_surfaces_from_records(
                    ctx,
                    bytes,
                    std::slice::from_ref(frame),
                    crate::families::a5a8::records::A5SurfaceScope::Owned,
                    &mut local,
                )? {
                    decoded.insert(surface.pos, surface.geometry);
                }
            }
            if frame.family() == Family::A {
                if let Entry::Vacant(slot) = decoded.entry(frame.byte_offset()) {
                    if let Some(payload) = payload(bytes, frame) {
                        let surface =
                            u32_nurbs_surface(ctx, payload, frame.byte_offset(), &mut local)?;
                        if let Some(surface) = surface {
                            slot.insert(surface);
                        }
                    }
                }
            }
            let notes = local.take_notes();
            if !notes.is_empty() {
                self.notes.entry(position).or_default().extend(notes);
            }
        }
        let decoded = Rc::new(decoded);
        if let Some(run) = run {
            self.by_run.insert(run, Rc::clone(&decoded));
        }
        Ok(decoded)
    }
}

/// The class-`5b` groups by source and logical start, with their positions.
fn sheet_group_positions(
    records: &[ConsolidatedRecord],
    sources: &[LogicalExtents],
    selected: Option<&SelectedGroups>,
) -> Result<BTreeMap<(usize, usize), usize>, cadmpeg_core::CodecError> {
    let mut groups = records
        .iter()
        .filter(|frame| frame.family() == Family::B && frame.is_body_group())
        .map(|frame| {
            (
                (frame.source_index(), frame.source_range().start),
                frame.byte_offset(),
            )
        })
        .collect::<BTreeMap<_, _>>();
    if let Some(selected) = selected {
        for &start in &selected.groups {
            let physical = sources[selected.source].physical(start).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(
                    "governing sheet root is outside its logical source",
                )
            })?;
            groups.entry((selected.source, start)).or_insert(physical);
        }
    }
    Ok(groups)
}

impl Sheets {
    /// Lists `face` as a member of its shell, with the container of the shell
    /// and the tag of the face.
    fn list(
        &mut self,
        (source, group_position): (usize, usize),
        members: &GroupMembers,
        (shell, face, opposed): (usize, usize, bool),
        physical: impl Fn(usize) -> Option<usize>,
    ) -> Option<(usize, Member)> {
        let alloc = &members.alloc;
        let position = |index: usize| physical(alloc.records[index].byte_offset());
        let face_position = position(face)?;
        let member = Member {
            body: (source, position(shell)?),
            forward: !opposed,
        };
        let roots = self.roots.entry(member.body).or_default();
        roots.insert(group_position);
        if let Some(&(container, order)) = members.faces.containers.get(&shell) {
            if let Some(container) = position(container) {
                let known = self.containers.entry(member.body);
                known.or_insert((container, order));
            }
        }
        let owners = self
            .members
            .entry((source, alloc.records[face].source_range().start))
            .or_default();
        if !owners.contains(&member) {
            owners.push(member);
        }
        if let Ok(tag) = u32::try_from(alloc.after(face)) {
            self.tags.insert((source, face_position), tag);
        }
        Some((face_position, member))
    }
}

pub(super) fn patches(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    stream: &Stream<'_>,
    carriers: &BTreeMap<usize, usize>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Sheets, cadmpeg_core::CodecError> {
    let &Stream {
        data,
        sources,
        records,
        selection,
    } = stream;
    let sources = sources
        .iter()
        .map(|source| LogicalExtents::of_source(source))
        .collect::<Result<Vec<_>, _>>()?;
    let selected = selection
        .map(|selection| selected_groups(ctx, data, &sources[selection.source], records, selection))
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
            let bytes = extents.read(ctx, data, ROSTER_SOURCE)?;
            Some(shown_wires::ShownWires::read(selected, &bytes, extents)?)
        }
        _ => None,
    };
    let selection = selected;
    let selected = selection.as_ref();
    let mut sheets = Sheets {
        shown_wires,
        roots: selected
            .map(|selected| selected.legacy_roots.clone())
            .unwrap_or_default(),
        ..Sheets::default()
    };
    let mut source_bytes = BTreeMap::new();
    let mut runs = RunCache::new(data, records);
    let mut run_tensors = RunTensors::default();
    let mut excluded_groups = 0usize;
    for ((source, start), group_position) in sheet_group_positions(records, &sources, selected)? {
        let extents = &sources[source];
        let bytes = match source_bytes.entry(source) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(extents.read(ctx, data, ROSTER_SOURCE)?),
        };
        let bytes = bytes.as_ref();
        let scope = GroupScope::of(selected, source);
        let group = parse_consolidated_allocation_record(bytes, start, bytes.len());
        let lists_faces = group.as_ref().is_some_and(|group| {
            scope.is_root(bytes, group) || scope.distant_faces(bytes, group).is_some()
        });
        if scope.governing().is_some() && !scope.selects(start) {
            if lists_faces {
                excluded_groups = excluded_groups.checked_add(1).ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("CATIA excluded group count overflow")
                })?;
            }
            continue;
        }
        let Some(group) = group else {
            sheets.unresolved_selected_groups = sheets
                .unresolved_selected_groups
                .checked_add(1)
                .ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("CATIA unresolved group count overflow")
                })?;
            continue;
        };
        if !lists_faces {
            let journal = scope.journal;
            let wire = scope.selects(start).then(|| {
                group_wire(
                    &mut runs,
                    bytes,
                    source,
                    (&group, group_position),
                    journal,
                    extents,
                    refusal,
                )
            });
            if let Some(wire) = wire.flatten() {
                sheets.selected_wire_count =
                    sheets.selected_wire_count.checked_add(1).ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("CATIA selected wire count overflow")
                    })?;
                sheets.wires.push(wire);
            } else {
                sheets.unresolved_selected_groups = sheets
                    .unresolved_selected_groups
                    .checked_add(1)
                    .ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("CATIA unresolved group count overflow")
                    })?;
            }
            continue;
        }
        let Some(members) = group_members(&mut runs, bytes, source, &group, scope) else {
            sheets.unresolved_selected_groups = sheets
                .unresolved_selected_groups
                .checked_add(1)
                .ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("CATIA unresolved group count overflow")
                })?;
            continue;
        };
        let alloc = &members.alloc;
        sheets.selected_face_count = sheets
            .selected_face_count
            .checked_add(members.faces.faces.len())
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("CATIA selected face count overflow")
            })?;
        let prefer_ends = !members.end_anchored
            && scope.governing().is_some()
            && alloc.supports_precede_group(bytes, &group, &members.faces.faces);
        let readings = RefCell::new(BTreeSet::new());
        let resolve_geometry = |index, reference| {
            alloc.resolve_geometry(
                index,
                reference,
                members.end_anchored,
                prefer_ends,
                &readings,
            )
        };
        let resolve = |index, reference, family, class| {
            let target = resolve_geometry(index, reference)?;
            let frame = alloc.records.get(target)?;
            (frame.family() == family && frame.class() == class).then_some(target)
        };
        let physical = |position| extents.physical(position);
        let run = alloc.records.first().filter(|_| members.shared_run);
        let tensors = run_tensors.read(
            ctx,
            bytes,
            run.map(|first| (source, first.source_range().start)),
            alloc,
            |position| !carriers.contains_key(&position),
            physical,
        )?;
        let trim_source = Source {
            bytes,
            records: &alloc.records,
            resolve: resolve_geometry,
            physical,
            tensors: &tensors,
            referenced_tensors: RefCell::default(),
            rolling: RollingSupports::default(),
        };
        let mut passes = FacePasses::new(ir, &trim_source, carriers);
        for &listed in &members.faces.faces {
            let place = (source, group_position);
            let Some((position, member)) = sheets.list(place, &members, listed, physical) else {
                continue;
            };
            sheets.listed_faces.push(position);
            let (_, face, _) = listed;
            let rectangle = boundary(bytes, &alloc.records, face, resolve, physical, true)
                .and_then(|boundary| {
                    let surface = *carriers.get(&boundary.carrier)?;
                    fit(ir, surface, position, member, &boundary)
                });
            passes.read_face(face, position, member, rectangle, refusal);
        }
        sheets.patches.extend(passes.run(refusal)?);
        let referenced = trim_source.referenced_tensors.take();
        sheets.referenced_tensors.extend(referenced);
        alloc.report_readings(source, &readings, refusal);
    }
    let scope_tensor_notes = selected.is_some_and(|selected| !selected.all_hidden);
    for (position, notes) in run_tensors.notes {
        if !scope_tensor_notes || sheets.referenced_tensors.contains(&position) {
            refusal.extend(notes);
        }
    }
    refusal.push_unselected_bodies_retained(excluded_groups, "consolidated class-5b flag-13");
    Ok(Sheets {
        selection,
        ..sheets
    })
}

#[cfg(test)]
mod tests {
    mod governing_roots;
    mod governing_supports;
    mod shared_faces;
}
