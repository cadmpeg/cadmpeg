// SPDX-License-Identifier: Apache-2.0
//! Section-location fields bounded by their successor records.

use super::{
    compact_section_location_frame, find_bytes, FeatureParameterFrame, FeatureParameterFrameKind,
    FeatureParameterFrameOwner, NAMELESS_PLACEMENT_HEADER,
};
use crate::{psb, scalar};

pub(super) fn plane_id(bytes: &[u8], offset: usize) -> (Option<u32>, usize) {
    let read = || {
        let end = offset.checked_add(3)?;
        let &[0xc0, high, low] = bytes.get(offset..end)? else {
            return None;
        };
        let id = (u32::from(high) << 8) | u32::from(low);
        (id >= 0x4000).then_some((Some(id), end))
    };
    if bytes.get(offset) == Some(&0xc0) {
        read().unwrap_or((None, offset))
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
    if tail.first() == Some(&psb::token::ENTITY_REF) {
        let (_, end) = psb::reference_id(tail, 1).ok()?;
        tail = tail.get(end..)?;
    }
    matches!(tail.first(), Some(0 | 1)).then_some(())?;
    let tail = tail.get(1..)?.strip_prefix(&[0x49])?;
    let (id, end) = plane_id(tail, 0);
    id?;
    tail.get(end..)?.strip_prefix(&[0xe1])
}

/// The placement frame of a feature record and whether the record states a copy.
pub(super) type FeaturePlacement = (FeatureParameterFrame, bool);

/// The last feature record in front of a definition.
#[derive(Debug, PartialEq)]
pub(super) enum EnclosingFeature {
    /// No feature record opens there.
    Absent,
    /// The record states no readable placement.
    Unplaced,
    Placed(FeaturePlacement),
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
    let tail = (previous..start).rev().find_map(|offset| {
        let feature = match region.get(offset)? {
            0xe3 => offset.checked_add(1)?,
            0xf7 => psb::reference_id(region, offset.checked_add(1)?).ok()?.1,
            _ => return None,
        };
        let (id, model) = plane_id(region, feature);
        id?;
        let fields = region.get(model..)?.strip_prefix(&[0xf6, 2])?;
        Some((offset, after_group(fields)?))
    });
    let Some((offset, tail)) = tail else {
        return EnclosingFeature::Absent;
    };
    feature_placement(offset, tail, cache)
        .map_or(EnclosingFeature::Unplaced, EnclosingFeature::Placed)
}

fn feature_placement(
    offset: usize,
    tail: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<FeaturePlacement> {
    let mut cursor = 0usize;
    if matches!(tail.get(cursor), Some(0xf0 | 0xf1)) {
        cursor = cursor.checked_add(1)?;
    }
    if tail.get(cursor) == Some(&psb::token::ENTITY_REF) {
        cursor = psb::reference_id(tail, cursor.checked_add(1)?).ok()?.1;
    }
    (tail.get(cursor) == Some(&0xe3)).then_some(())?;
    let body = tail.get(cursor.checked_add(1)?..)?;
    let length = scalar::decode_compact_plane_rotation_prefix(body, cache)
        .map(|(_, length)| length)
        .or_else(|| {
            let length = cadmpeg_core::bytes::find_in(body, &[0xf6, 0], 0, body.len())?;
            scalar::decode_compact_plane_rotation(body.get(..length)?, cache)?.err()?;
            Some(length)
        })?;
    let after = body.get(length..)?.strip_prefix(&[0xf6, 0])?;
    Some((
        FeatureParameterFrame {
            kind: FeatureParameterFrameKind::Transform,
            owner: FeatureParameterFrameOwner::PlacementRecord,
            decoded_values: None,
            body: body.get(..length)?.to_vec(),
            offset,
        },
        positional_copy(after, cache),
    ))
}

/// Whether the transform array after a placement body states a copy. The first
/// array whose opening row holds a type, a key, an index, and a transform is
/// that array.
fn positional_copy(bytes: &[u8], cache: &scalar::ScalarCache) -> bool {
    cadmpeg_core::bytes::find_iter(bytes, &[psb::token::ARRAY_OPEN])
        .filter_map(|offset| bytes.get(offset..))
        .find_map(|array| match transform_array(array, false, cache) {
            TransformArray::Absent => None,
            TransformArray::WithoutCopy => Some(false),
            TransformArray::CopyOrUnread => Some(true),
        })
        .unwrap_or(false)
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
    (header..end)
        .filter_map(|offset| {
            (region.get(offset) == Some(&psb::token::ENTITY_REF)).then_some(())?;
            let (_, body_start) = psb::reference_id(region, offset.checked_add(1)?).ok()?;
            let tail = region.get(body_start..)?;
            let (_, length) = scalar::decode_compact_plane_rotation_prefix(tail, cache)?;
            successors(tail, length)?;
            let body = tail.get(..length)?;
            Some(FeatureParameterFrame {
                kind: FeatureParameterFrameKind::LocalSystem,
                owner: FeatureParameterFrameOwner::SectionLocation,
                decoded_values: compact_section_location_frame(body, cache),
                body: body.to_vec(),
                offset,
            })
        })
        .collect()
}

/// What the rows of one transform array state about a copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransformArray {
    /// The bytes hold no array, an empty array, or no opening transform row.
    Absent,
    /// Every row type is read and none is a copy.
    WithoutCopy,
    /// A row is a copy, or a row type cannot be read.
    CopyOrUnread,
}

/// Reads the rows of an array. A `labelled` array is a transform array by its
/// field name; any other one only once its opening row holds a transform.
fn transform_array(bytes: &[u8], labelled: bool, cache: &scalar::ScalarCache) -> TransformArray {
    const COPY_ROW: u32 = 20;
    let mut opened = labelled;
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
            if kind == COPY_ROW && opened {
                return Some(TransformArray::CopyOrUnread);
            }
            if opened && index.checked_add(1)? == count {
                return Some(TransformArray::WithoutCopy);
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
            let length = scalar::decode_compact_plane_rotation_prefix(view.unread(), cache)
                .or_else(|| scalar::decode_cylinder_rotation_prefix(view.unread(), cache))?
                .1;
            view.skip(length)?;
            opened = true;
            if kind == COPY_ROW {
                return Some(TransformArray::CopyOrUnread);
            }
            if index.checked_add(1)? == count {
                return Some(TransformArray::WithoutCopy);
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
        TransformArray::CopyOrUnread
    } else {
        TransformArray::Absent
    })
}

/// The first named transform array between `start` and `end` that states a copy
/// or that cannot be read.
pub(super) fn named_copy(
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> Option<usize> {
    const LABEL: &[u8] = b"trf_arr\0";
    let mut from = start;
    while let Some(array) = find_bytes(payload, LABEL, from, end) {
        let rows = array.checked_add(LABEL.len())?;
        let bytes = payload.get(rows..end)?;
        let null = match bytes {
            [0xf1..=0xf3, rest @ ..] => rest,
            rest => rest,
        }
        .first()
        .is_some_and(|byte| matches!(byte, 0xe1 | 0xf6));
        if !null && transform_array(bytes, true, cache) == TransformArray::CopyOrUnread {
            return Some(array);
        }
        from = rows;
    }
    None
}

#[cfg(test)]
mod tests;
