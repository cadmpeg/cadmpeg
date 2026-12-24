// SPDX-License-Identifier: Apache-2.0
//! Source-local membership of a wide packed face roster.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use crate::layout::consolidated_wide_face_roster_prefix as prefix;
use crate::wire::bytes::allocation_reference;
use crate::wire::records::{
    parse_consolidated_record, records_are_contiguous, ConsolidatedFamily as Family,
    ConsolidatedFrameFlag as Flag, ConsolidatedRecord, SourceExtent,
};

pub(super) type RecordKey = (usize, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Member {
    pub(super) body: RecordKey,
    pub(super) forward: bool,
}

pub(super) type SheetMembers = BTreeMap<RecordKey, Vec<Member>>;
pub(super) type BodyRoots = BTreeMap<RecordKey, BTreeSet<usize>>;

pub(super) fn fallback_members(
    key: RecordKey,
    face: usize,
    legacy: Member,
    sheets: &SheetMembers,
    recovered: &BTreeSet<(RecordKey, usize)>,
) -> Vec<Member> {
    sheets
        .get(&key)
        .map_or(std::slice::from_ref(&legacy), Vec::as_slice)
        .iter()
        .copied()
        .filter(|member| !recovered.contains(&(member.body, face)))
        .collect()
}

pub(super) fn payload<'a>(bytes: &'a [u8], frame: &ConsolidatedRecord) -> Option<&'a [u8]> {
    bytes.get(frame.payload()?)
}

fn is_frame(frame: &ConsolidatedRecord, family: Family, class: u8) -> bool {
    frame.family() == family && frame.class() == class && frame.flag() == Flag::Flag03
}

pub(super) fn wide_roster(bytes: &[u8], flags: u8) -> Option<(Vec<usize>, &[u8])> {
    if *bytes.get(prefix::MARKER)? != 0x18 {
        return None;
    }
    let count = usize::from(View::u16_le_at(bytes, prefix::FACE_COUNT)?);
    let mut view = View::over_retained(bytes.get(prefix::LEN..)?);
    if count == 0 || view.u8()? != 0x03 {
        return None;
    }
    view.counted(u64::try_from(count - 1).ok()?, 2)?;
    let mut refs = Vec::new();
    refs.push(0);
    for _ in 1..count {
        let allocation = match view.u8()? {
            0x06 => u32::from(view.u8()?),
            0x0a => u32::from(view.u16_le()?),
            0x0e => {
                let low = u32::from(view.u16_le()?);
                low | (u32::from(view.u8()?) << 16)
            }
            _ => return None,
        };
        let allocation = usize::try_from(allocation).ok()?;
        if allocation <= *refs.last()? {
            return None;
        }
        refs.push(allocation);
    }
    Some((refs, roster_bits(view, count, flags)?))
}

pub(super) fn sheet_references(
    bytes: &[u8],
    family: Family,
) -> Option<(Vec<crate::wire::bytes::AllocationReference>, &[u8])> {
    sheet_references_with_flags(bytes, family, 3)
}

pub(super) fn sheet_references_with_flags(
    bytes: &[u8],
    family: Family,
    flags: u8,
) -> Option<(Vec<crate::wire::bytes::AllocationReference>, &[u8])> {
    let (count, mut at) = match (*bytes.first()?, family) {
        (0x18, Family::A | Family::B) => (usize::from(View::u16_le_at(bytes, 1)?), 3),
        (0x08, Family::A | Family::B) => (usize::from(*bytes.get(1)?), 2),
        (lead, _) => (usize::from(lead.checked_sub(0x80)?), 1),
    };
    if count == 0 {
        return None;
    }
    View::over_retained(bytes.get(at..)?).counted(u64::try_from(count).ok()?, 1)?;
    let references = (0..count)
        .map(|_| allocation_reference(bytes, &mut at))
        .collect::<Option<Vec<_>>>()?;
    Some((
        references,
        roster_bits(View::over_retained(bytes.get(at..)?), count, flags)?,
    ))
}

fn roster_bits(view: View<'_>, count: usize, flags: u8) -> Option<&[u8]> {
    let mut view = view;
    let tail = view.take(view.remaining())?;
    roster_tail(tail, count).filter(|bits| bits[0] & 0x0f == flags)
}

/// Read the control nibble and member bits that end a class-`61` sheet frame.
/// The terminal is one byte with or without a zero byte before the bits, or a
/// 16-bit word.
pub(super) fn roster_tail(tail: &[u8], count: usize) -> Option<&[u8]> {
    let used = count.checked_add(4)?;
    let bit_bytes = used.div_ceil(8);
    let bits = match tail.len().checked_sub(bit_bytes)? {
        1 => tail.strip_suffix(&[0x03]).or(tail.strip_suffix(&[0x01]))?,
        2 => tail
            .strip_suffix(&[0xff, 0xff])
            .or(tail.strip_suffix(&[0x00, 0x00]))
            .or_else(|| {
                let bits = tail.strip_prefix(&[0x00])?;
                bits.strip_suffix(&[0x03]).or(bits.strip_suffix(&[0x01]))
            })?,
        _ => return None,
    };
    (matches!(bits.first()? & 0x0f, 1 | 3) && (used % 8 == 0 || bits.last()? >> (used % 8) == 0))
        .then_some(bits)
}

pub(super) fn allocation_width(frame: &ConsolidatedRecord) -> Option<usize> {
    let step = usize::try_from(frame.token().compact_operand()?.value()).ok()?;
    (step > 0).then_some(step)
}

fn walk(
    bytes: &[u8],
    root: usize,
    limit: usize,
    refs: &[usize],
    bits: &[u8],
) -> Option<Vec<(usize, bool)>> {
    let mut position = root;
    let mut allocation = 0usize;
    let mut faces = Vec::new();
    for (slot, &target) in refs.iter().enumerate() {
        loop {
            let frame = parse_consolidated_record(bytes, position, limit)?;
            if is_frame(&frame, Family::B, 0x65) || allocation > target {
                return None;
            }
            let width = allocation_width(&frame)?;
            let start = position;
            position = frame.range()?.end;
            let first_slot = allocation;
            allocation = allocation.checked_add(width)?;
            if first_slot == target {
                if !is_frame(&frame, Family::B, 0x5f) || width != 1 {
                    return None;
                }
                let bit = slot + 4;
                faces.push((start, (bits[bit / 8] >> (bit % 8)) & 1 != 0));
                break;
            }
        }
    }
    Some(faces)
}

pub(super) fn logical_bytes<'a>(
    ctx: &DecodeContext<'_>,
    data: &'a [u8],
    extents: &[SourceExtent],
) -> Result<Cow<'a, [u8]>, CodecError> {
    if let [extent] = extents {
        return Ok(Cow::Borrowed(&data[extent.range()]));
    }
    let length = extents.iter().try_fold(0usize, |size, extent| {
        size.checked_add(extent.range().len())
            .ok_or_else(|| CodecError::malformed("CATIA roster source length overflow"))
    })?;
    let mut bytes = ctx.alloc_filled(length, 0, "CATIA face roster source")?;
    let mut at = 0;
    for extent in extents {
        let range = extent.range();
        bytes[at..at + range.len()].copy_from_slice(&data[range.clone()]);
        at += range.len();
    }
    Ok(Cow::Owned(bytes))
}

pub(super) fn legacy_body(group: &[ConsolidatedRecord], data: &[u8]) -> bool {
    let [body, shell, roster] = group else {
        return false;
    };
    is_frame(body, Family::B, 0x65)
        && is_frame(shell, Family::B, 0x60)
        && is_frame(roster, Family::A, 0x61)
        && [body, shell, roster]
            .iter()
            .all(|frame| u8::from(frame.width()) == 1 && frame.header_token() == 5)
        && payload(data, body) == Some(&[0x81, 0x03, 0x05, 0x0d])
        && payload(data, shell) == Some(&[0x81, 0x03])
        && records_are_contiguous(group)
}

pub(super) fn members(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    records: &[ConsolidatedRecord],
) -> Result<BTreeMap<RecordKey, Member>, CodecError> {
    let mut roots: BTreeMap<usize, Vec<(&ConsolidatedRecord, &ConsolidatedRecord)>> =
        BTreeMap::new();
    for group in records.windows(3) {
        if legacy_body(group, data) {
            let body = &group[0];
            let roster = &group[2];
            roots
                .entry(body.source_index())
                .or_default()
                .push((body, roster));
        }
    }
    let mut result = BTreeMap::new();
    for (source, roots) in roots {
        let bytes = logical_bytes(ctx, data, &sources[source])?;
        for (index, &(body, roster)) in roots.iter().enumerate() {
            let Some((refs, bits)) = payload(data, roster).and_then(|bytes| wide_roster(bytes, 1))
            else {
                continue;
            };
            let limit = roots
                .get(index + 1)
                .map_or(bytes.len(), |(next, _)| next.source_range().start);
            let Some(faces) = walk(&bytes, roster.source_range().end, limit, &refs, bits) else {
                continue;
            };
            for (face, forward) in faces {
                result.insert(
                    (source, face),
                    Member {
                        body: (source, body.byte_offset()),
                        forward,
                    },
                );
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_recovery_retains_each_unrecovered_native_owner() {
        let legacy = Member {
            body: (0, 10),
            forward: false,
        };
        let first = Member {
            body: (0, 20),
            forward: true,
        };
        let second = Member {
            body: (0, 30),
            forward: false,
        };
        let sheets = [((0, 100), vec![first, second])].into();
        let recovered = [((0, 20), 200)].into();
        assert_eq!(
            fallback_members((0, 100), 200, legacy, &sheets, &recovered),
            vec![second]
        );
        assert_eq!(
            fallback_members((0, 101), 201, legacy, &sheets, &recovered),
            vec![legacy]
        );
        assert_eq!(
            fallback_members((0, 100), 200, legacy, &sheets, &BTreeSet::new()),
            vec![first, second]
        );
    }

    #[test]
    fn a_roster_tail_has_an_optional_zero_byte_and_two_terminal_widths() {
        let bits = [0x33];
        for tail in [
            &[0x33, 0x03][..],
            &[0x33, 0x01],
            &[0x00, 0x33, 0x03],
            &[0x33, 0xff, 0xff],
            &[0x33, 0x00, 0x00],
        ] {
            assert_eq!(roster_tail(tail, 2), Some(&bits[..]));
        }
        for tail in [
            &[0x33][..],
            &[0x33, 0x05],
            &[0x73, 0x03],
            &[0x32, 0x03],
            &[0x01, 0x33, 0x03],
        ] {
            assert_eq!(roster_tail(tail, 2), None);
        }
    }

    #[test]
    fn wide_roster_uses_allocation_width_and_member_bits_across_extents() {
        let header = [
            0xb2, 0x03, 0x65, 4, 5, 0x81, 0x03, 0x05, 0x0d, 0xb2, 0x03, 0x60, 2, 5, 0x81, 0x03,
            0xa5, 0x03, 0x61, 9, 0, 0, 0, 5, 0x18, 2, 0, 3, 0x06, 4, 0, 0x21, 3,
        ];
        let face = [0xb2, 0x03, 0x5f, 4, 5, 0x82, 0x07, 0x03, 0x05];
        let multi = [0xb2, 0x03, 0x25, 1, 0x0d, 0];
        let mut bytes = [header.as_slice(), &face, &multi, &face].concat();
        let last = header.len() + face.len() + multi.len();
        let split = header.len() + face.len();
        bytes.splice(split..split, [0xff; 7]);
        let sources = vec![vec![
            SourceExtent::within(&bytes, 0, split).expect("valid fixture roster"),
            SourceExtent::within(&bytes, split + 7, bytes.len()).expect("valid fixture roster"),
        ]];
        let records = crate::wire::records::consolidated_records_in_sources(&bytes, &sources)
            .expect("valid fixture roster");
        crate::test_support::with_service_context(|ctx| {
            let found = members(ctx, &bytes, &sources, &records).expect("valid fixture roster");
            assert_eq!(found.len(), 2);
            assert_eq!(found[&(0, header.len())].body, (0, 0));
            assert!(!found[&(0, header.len())].forward);
            assert!(found[&(0, last)].forward);

            let mut bad = bytes.clone();
            bad[29] = 3;
            assert!(members(ctx, &bad, &sources, &records)
                .expect("valid fixture roster")
                .is_empty());
        });
    }
}
