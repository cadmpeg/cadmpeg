// SPDX-License-Identifier: Apache-2.0
//! Section-location fields bounded by their successor records.

use super::{
    compact_section_location_frame, find_bytes, FeatureParameterFrame, FeatureParameterFrameKind,
    FeatureParameterFrameOwner, NAMELESS_PLACEMENT_HEADER,
};
use crate::{psb, scalar};
use cadmpeg_ir::scalar::FiniteVector;

pub(super) fn plane_id(bytes: &[u8], offset: usize) -> (Option<u32>, usize) {
    if bytes.get(offset) == Some(&0xc0) {
        psb::canonical_packed_int(bytes, offset).map_or((None, offset), |(id, end)| (Some(id), end))
    } else {
        super::segment_int(bytes, offset)
    }
}

fn after_group(bytes: &[u8]) -> Option<&[u8]> {
    if let Some(tail) = bytes.strip_prefix(&[0xe1]) {
        return Some(tail);
    }
    let mut tail = bytes.strip_prefix(&[0xe3])?;
    if tail.starts_with(b"\xe0\x01id\0") {
        tail = tail.strip_prefix(b"\xe0\x01id\0")?;
        matches!(tail.first(), Some(0 | 1)).then_some(())?;
        tail = tail
            .get(1..)?
            .strip_prefix(b"\xe0\x01type\0\x49\xe0\x01head_feat_id\0")?;
        let (id, end) = plane_id(tail, 0);
        id?;
        return tail.get(end..)?.strip_prefix(b"\xe0\x00more_info\0\xe1");
    }
    tail = tail.get(psb::skip_entity_ref(tail, 0)?..)?;
    matches!(tail.first(), Some(0 | 1)).then_some(())?;
    let tail = tail.get(1..)?.strip_prefix(&[0x49])?;
    let (id, end) = plane_id(tail, 0);
    id?;
    tail.get(end..)?.strip_prefix(&[0xe1])
}

/// The placement that a feature record states.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct FeaturePlacement {
    pub(super) frame: FeatureParameterFrame,
    /// The transform of the copy row, where the feature is a copy. It has no
    /// values when the array does not state exactly one readable copy row.
    pub(super) copy: Option<FeatureParameterFrame>,
}

/// The last feature record in front of a definition.
#[derive(Debug, PartialEq)]
pub(super) enum EnclosingFeature {
    /// No feature record opens there.
    Absent,
    /// The record states no readable placement.
    Unplaced,
    Placed(Box<FeaturePlacement>),
}

/// The feature of the positional record that opens at `offset`, and the fields
/// after its group.
pub(super) fn feature_record(region: &[u8], offset: usize) -> Option<(u32, &[u8])> {
    let feature = match region.get(offset)? {
        0xe3 => offset.checked_add(1)?,
        0xf7 => psb::reference_id(region, offset.checked_add(1)?).ok()?.1,
        _ => return None,
    };
    let (id, model) = plane_id(region, feature);
    let id = id?;
    let fields = region.get(model..)?.strip_prefix(&[0xf6, 2])?;
    Some((id, after_group(fields)?))
}

/// The last feature record that opens between `previous` and `start`.
pub(super) fn enclosing_placement(
    payload: &[u8],
    previous: usize,
    start: usize,
    cache: &scalar::ScalarCache,
) -> EnclosingFeature {
    let Some(region) = payload.get(..start) else {
        return EnclosingFeature::Absent;
    };
    let tail = (previous..start)
        .rev()
        .find_map(|offset| Some((offset, feature_record(region, offset)?.1)));
    let Some((offset, tail)) = tail else {
        return EnclosingFeature::Absent;
    };
    feature_placement(offset, tail, cache).map_or(EnclosingFeature::Unplaced, |placement| {
        EnclosingFeature::Placed(Box::new(placement))
    })
}

/// The placement that the fields of the record at `offset` state.
pub(super) fn feature_placement(
    offset: usize,
    tail: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<FeaturePlacement> {
    let mut cursor = 0usize;
    if matches!(tail.get(cursor), Some(0xf0 | 0xf1)) {
        cursor = cursor.checked_add(1)?;
    }
    cursor = psb::skip_entity_ref(tail, cursor)?;
    (tail.get(cursor) == Some(&0xe3)).then_some(())?;
    let body = tail.get(cursor.checked_add(1)?..)?;
    let closed = |length: usize| body.get(length..)?.strip_prefix(&[0xf6, 0]);
    let read = rigid_lanes(body, cache).filter(|(_, length)| closed(*length).is_some());
    let (decoded_values, length) = match read {
        Some((lanes, length)) => (Some(lanes), length),
        None => (
            None,
            cadmpeg_core::bytes::find_in(body, &[0xf6, 0], 0, body.len())?,
        ),
    };
    let stated = body.get(..length)?;
    let copy_frame = |decoded_values, body: &[u8]| FeatureParameterFrame {
        kind: FeatureParameterFrameKind::Transform,
        owner: FeatureParameterFrameOwner::CopyTransform,
        decoded_values,
        body: body.to_vec(),
        offset,
    };
    let copy = match positional_array(closed(length)?, cache) {
        TransformArray::Absent | TransformArray::WithoutCopy => None,
        TransformArray::Copy(row) => Some(copy_frame(Some(row.lanes), row.body)),
        TransformArray::Unread => Some(copy_frame(None, &[])),
    };
    let refused =
        || scalar::decode_compact_plane_rotation(stated, cache).is_some_and(|frame| frame.is_err());
    (decoded_values.is_some() || copy.is_some() || refused()).then(|| FeaturePlacement {
        frame: FeatureParameterFrame {
            kind: FeatureParameterFrameKind::Transform,
            owner: FeatureParameterFrameOwner::PlacementRecord,
            decoded_values,
            body: stated.to_vec(),
            offset,
        },
        copy,
    })
}

/// The axes and the origin of a rotation or a reflection, and its byte length.
fn rigid_lanes(bytes: &[u8], cache: &scalar::ScalarCache) -> Option<(FiniteVector<12>, usize)> {
    if let Some((supports, length)) = scalar::decode_compact_plane_rotation_prefix(bytes, cache) {
        return Some((scalar::support_slots_frame(supports, true)?, length));
    }
    if let Some(frame) = scalar::decode_rigid_frame_prefix(bytes) {
        return Some((frame.lanes, frame.length));
    }
    let (slots, length) = scalar::decode_cylinder_rotation_prefix(bytes, cache)?;
    Some((scalar::frame_columns(slots)?, length))
}

/// The transform array after a placement body. The first array whose opening
/// row holds a type, a key, an index, and a transform is that array.
fn positional_array<'a>(bytes: &'a [u8], cache: &scalar::ScalarCache) -> TransformArray<'a> {
    cadmpeg_core::bytes::find_iter(bytes, &[psb::token::ARRAY_OPEN])
        .filter_map(|offset| bytes.get(offset..))
        .map(|array| transform_array(array, false, cache))
        .find(|array| *array != TransformArray::Absent)
        .unwrap_or(TransformArray::Absent)
}

pub(super) fn labelled_successors(bytes: &[u8], offset: usize) -> bool {
    let read = || {
        let tail = bytes.get(offset..)?;
        let tail = tail.strip_prefix(b"\xe0\x01entities_to_hide\0")?;
        let mut cursor = 0usize;
        if matches!(tail.get(cursor), Some(0xf1..=0xf3)) {
            cursor = cursor.checked_add(1)?;
        }
        match tail.get(cursor) {
            Some(0xe1) => cursor = cursor.checked_add(1)?,
            Some(&psb::token::ARRAY_OPEN) => {
                let (count, next) = psb::reference_id(tail, cursor.checked_add(1)?).ok()?;
                cursor = next;
                (usize::try_from(count).ok()? <= tail.len().checked_sub(cursor)?).then_some(())?;
                for _ in 0..count {
                    let (_, next) = psb::reference_id(tail, cursor).ok()?;
                    (next > cursor).then_some(())?;
                    cursor = next;
                }
            }
            _ => return None,
        }
        tail.get(cursor..)?
            .starts_with(b"\xe0\x00rigid_data\0")
            .then_some(())
    };
    read().is_some()
}

fn successors(bytes: &[u8], mut cursor: usize) -> Option<()> {
    if bytes.get(cursor) == Some(&psb::token::ENTITY_REF) {
        let (_, next) = psb::reference_id(bytes, cursor.checked_add(1)?).ok()?;
        cursor = next;
        while let Ok((_, next)) = psb::reference_id(bytes, cursor) {
            (next > cursor).then_some(())?;
            cursor = next;
        }
    }
    for can_open in [false, true, false, true] {
        if matches!(bytes.get(cursor), Some(0xf0 | 0xf1)) {
            cursor = cursor.checked_add(1)?;
        }
        match bytes.get(cursor) {
            Some(0xe1) => {}
            Some(0xe3) if can_open => {}
            _ => return None,
        }
        cursor = cursor.checked_add(1)?;
    }
    Some(())
}

pub(super) fn unlabelled(
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> Vec<FeatureParameterFrame> {
    let header = find_bytes(payload, NAMELESS_PLACEMENT_HEADER, start, end)
        .or_else(|| find_bytes(payload, b"\x07S2D", start, end))
        .or_else(|| {
            let name = payload.get(start..end)?.strip_prefix(b"\xe3S2D")?;
            let length = name.iter().position(|byte| *byte == 0)?;
            (length > 0 && name.get(..length)?.iter().all(u8::is_ascii_digit)).then_some(start)
        });
    let Some(header) = header else {
        return Vec::new();
    };
    let Some(region) = payload.get(..end) else {
        return Vec::new();
    };
    let mut last_body = None;
    (header..end)
        .filter_map(|offset| {
            let next = offset.checked_add(1)?;
            let body_start = match *region.get(offset)? {
                psb::token::ENTITY_REF => psb::reference_id(region, next).ok()?.1,
                psb::token::COMPOUND_OPEN => next,
                _ => return None,
            };
            let tail = region.get(body_start..)?;
            let (decoded_values, length) = location_prefix(tail, cache)?;
            successors(tail, length)?;
            // The last byte of a wide class reference can be `e2`.
            (last_body.replace(body_start) != Some(body_start)).then_some(())?;
            Some(FeatureParameterFrame {
                kind: FeatureParameterFrameKind::LocalSystem,
                owner: FeatureParameterFrameOwner::SectionLocation,
                decoded_values,
                body: tail.get(..length)?.to_vec(),
                offset,
            })
        })
        .collect()
}

/// The frame that opens `tail` and its byte length. A body in the compact
/// rotation language is not read in another one.
fn location_prefix(
    tail: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<(Option<FiniteVector<12>>, usize)> {
    if let Some((_, length)) = scalar::decode_compact_plane_rotation_prefix(tail, cache) {
        return Some((
            compact_section_location_frame(tail.get(..length)?, cache),
            length,
        ));
    }
    scalar::decode_compact_plane_rotation(tail, cache)
        .is_none()
        .then_some(())?;
    let frame = scalar::decode_rigid_frame_prefix(tail).filter(|frame| !frame.mirrored)?;
    Some((Some(frame.lanes), frame.length))
}

/// The transform of one type-20 row.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CopyRow<'a> {
    lanes: FiniteVector<12>,
    body: &'a [u8],
}

/// What the rows of one transform array state about a copy.
#[derive(Debug, Clone, Copy, PartialEq)]
enum TransformArray<'a> {
    /// The bytes hold no array, an empty array, or no opening transform row.
    Absent,
    /// Every row type is read and none is a copy.
    WithoutCopy,
    /// Every row is read and one of them is a copy.
    Copy(CopyRow<'a>),
    /// The array states more than one copy, or a row cannot be read.
    Unread,
}

/// Reads the rows of an array. A `labelled` array is a transform array by its
/// field name; any other one only once its opening row holds a transform.
fn transform_array<'a>(
    bytes: &'a [u8],
    labelled: bool,
    cache: &scalar::ScalarCache,
) -> TransformArray<'a> {
    const COPY_ROW: u32 = 20;
    let mut opened = labelled;
    let mut copy = None;
    let mut read = || {
        let mut view = cadmpeg_core::decode::View::over_retained(bytes);
        if matches!(view.unread().first(), Some(0xf1..=0xf3)) {
            view.skip(1)?;
        }
        let count = psb::array_header(&mut view, psb::complete_compact)
            .ok()?
            .count
            .get();
        if count == 0 {
            return Some(TransformArray::Absent);
        }
        psb::expect(&mut view, &[0xe3])?;
        for index in 0..count {
            let named = view.unread().starts_with(b"\xe0\x01type\0");
            if named {
                psb::expect(&mut view, b"\xe0\x01type\0")?;
            } else if index == 0 {
                psb::expect(&mut view, &[psb::token::ENTITY_REF])?;
                psb::complete_compact(&mut view)?;
            }
            let kind = psb::complete_compact(&mut view)?;
            let last = index.checked_add(1)? == count;
            if opened && last && kind != COPY_ROW {
                return Some(copy.map_or(TransformArray::WithoutCopy, TransformArray::Copy));
            }
            for label in [b"\xe0\x01key\0".as_slice(), b"\xe0\x01idx\0"] {
                if named {
                    psb::expect(&mut view, label)?;
                }
                if view.unread().first() == Some(&0xf6) {
                    view.skip(1)?;
                } else {
                    psb::complete_compact(&mut view)?;
                }
            }
            if named {
                psb::expect(&mut view, b"\xe0\x02transf\0\xf9\x04\x03")?;
            }
            let (lanes, length) = rigid_lanes(view.unread(), cache)?;
            let body = view.take(length)?;
            opened = true;
            if kind == COPY_ROW && copy.replace(CopyRow { lanes, body }).is_some() {
                return Some(TransformArray::Unread);
            }
            if last {
                return Some(copy.map_or(TransformArray::WithoutCopy, TransformArray::Copy));
            }
            if index == 0 {
                psb::expect(&mut view, &[0xf1, psb::token::ENTITY_REF])?;
                psb::complete_compact(&mut view)?;
            }
            psb::expect(&mut view, &[0xe3])?;
        }
        None
    };
    let state = read();
    state.unwrap_or(if opened {
        TransformArray::Unread
    } else {
        TransformArray::Absent
    })
}

/// The placement frame that a labelled placement record states.
pub(super) fn placement_values(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<FiniteVector<12>> {
    rigid_lanes(body, cache)
        .filter(|(_, length)| *length == body.len())
        .map(|(lanes, _)| lanes)
}

/// What the named transform arrays of a definition state about a copy.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct NamedCopy {
    /// The offset of the first array that states a copy or cannot be read.
    pub(super) array: usize,
    /// The one copy row. It is absent when the arrays state more than one copy
    /// or when one of them cannot be read.
    pub(super) transform: Option<FeatureParameterFrame>,
}

/// The copy that the named transform arrays between `start` and `end` state.
pub(super) fn named_copy(
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> Option<NamedCopy> {
    const LABEL: &[u8] = b"trf_arr\0";
    let mut from = start;
    let mut found: Option<NamedCopy> = None;
    while let Some(array) = find_bytes(payload, LABEL, from, end) {
        let rows = array.checked_add(LABEL.len())?;
        let bytes = payload.get(rows..end)?;
        let null = match bytes {
            [0xf1..=0xf3, rest @ ..] => rest,
            rest => rest,
        }
        .first()
        .is_some_and(|byte| matches!(byte, 0xe1 | 0xf6));
        from = rows;
        if null {
            continue;
        }
        let transform = match transform_array(bytes, true, cache) {
            TransformArray::Absent | TransformArray::WithoutCopy => continue,
            TransformArray::Copy(row) => Some(FeatureParameterFrame {
                kind: FeatureParameterFrameKind::Transform,
                owner: FeatureParameterFrameOwner::CopyTransform,
                decoded_values: Some(row.lanes),
                body: row.body.to_vec(),
                offset: array,
            }),
            TransformArray::Unread => None,
        };
        found = Some(match found {
            None => NamedCopy { array, transform },
            Some(first) => NamedCopy {
                transform: None,
                ..first
            },
        });
    }
    found
}

#[cfg(test)]
mod tests;
