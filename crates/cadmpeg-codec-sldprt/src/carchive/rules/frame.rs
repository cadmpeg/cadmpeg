// SPDX-License-Identifier: Apache-2.0
//! The flagged frame that many objects store: a flag byte, twelve
//! little-endian f64 (a rotation and a translation) when it is `1` and three (a
//! translation) when it is `0`, then the scale f64 `1`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::reader::{bad, Reader, Res, V};
use super::feature::f64s;
use crate::layout::listed_component_placement as straight;
use crate::layout::listed_component_placement_turned as turned;
use cadmpeg_core::decode::View;

fn value_count(flag: u8) -> Option<usize> {
    match flag {
        0 => Some(3),
        1 => Some(12),
        _ => None,
    }
}

/// The twelve or three numbers of the frame at the read position. `what` names
/// the frame in an error.
pub(crate) fn frame(r: &mut Reader<'_>, what: &str) -> Res<Vec<V>> {
    let at = r.p;
    let Some(count) = value_count(r.u8()?) else {
        return Err(bad(format!("{what} flag at +{at}")));
    };
    let values = f64s(r, count)?;
    let scale_at = r.p;
    if r.f64()? != 1.0 {
        return Err(bad(format!("{what} scale at +{scale_at}")));
    }
    Ok(values)
}

/// Where the frame at `at` ends, behind its scale, or `None` when no frame
/// stands there.
pub(crate) fn frame_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    stored_frame_end(r.b, at)
}

fn stored_frame_end(bytes: &[u8], at: usize) -> Option<usize> {
    let fields = fields_at(bytes, at)?;
    (View::f64_le_at(bytes, fields.scale)? == 1.0).then_some(fields.end)
}

/// Where the translation and the scale of a frame stand, and where the frame ends.
pub(crate) struct FrameFields {
    pub(crate) translation: usize,
    pub(crate) scale: usize,
    pub(crate) end: usize,
}

/// The places of the frame whose flag byte is at `at`.
pub(crate) fn fields_at(bytes: &[u8], at: usize) -> Option<FrameFields> {
    let (translation, scale, len) = match *bytes.get(at)? {
        straight::TURNED_VALUE => (straight::TRANSLATION, straight::SCALE, straight::LEN),
        turned::TURNED_VALUE => (turned::TRANSLATION, turned::SCALE, turned::LEN),
        _ => return None,
    };
    Some(FrameFields {
        translation: at.checked_add(translation)?,
        scale: at.checked_add(scale)?,
        end: at.checked_add(len)?,
    })
}

/// The numbers of a stored frame.
pub(crate) struct StoredFrame {
    pub(crate) rotation: Option<[f64; 9]>,
    pub(crate) translation: [f64; 3],
    pub(crate) end: usize,
}

/// The frame at `at` in `bytes`, when its numbers are finite.
pub(crate) fn stored_frame(bytes: &[u8], at: usize) -> Option<StoredFrame> {
    let end = stored_frame_end(bytes, at)?;
    let fields = fields_at(bytes, at)?;
    Some(StoredFrame {
        rotation: match bytes[at] {
            straight::TURNED_VALUE => None,
            _ => Some(View::finite_f64s_le_at::<9>(
                bytes,
                at.checked_add(turned::ROTATION)?,
            )?),
        },
        translation: View::finite_f64s_le_at::<3>(bytes, fields.translation)?,
        end,
    })
}

/// Whether two compact transforms (u16 `0`, three f64, scale f64 `1`) stand at `at`.
pub(crate) fn transform_pair_at(r: &Reader<'_>, at: usize) -> bool {
    const TRANSFORM: usize = 2 + 8 * 3;
    let Some(scale0) = at.checked_add(TRANSFORM) else {
        return false;
    };
    let Some(second) = scale0.checked_add(8) else {
        return false;
    };
    let Some(scale1) = second.checked_add(TRANSFORM) else {
        return false;
    };
    r.zeros(at, 2)
        && r.pf64(scale0).is_ok_and(|v| v == 1.0)
        && r.zeros(second, 2)
        && r.pf64(scale1).is_ok_and(|v| v == 1.0)
}

/// Reads two compact transforms (u16 `0`, three f64, scale f64 `1`) and returns
/// each transform's three values (plus its scale when `include_scale`).
pub(crate) fn read_transform_pair(r: &mut Reader<'_>, include_scale: bool) -> Res<[Vec<V>; 2]> {
    let mut read_one = || -> Res<Vec<V>> {
        r.expect_zeros(2, "transform u16 0")?;
        let mut values = f64s(r, 3)?;
        let scale = r.f64()?;
        if include_scale {
            values.push(V::from(scale));
        }
        Ok(values)
    };
    Ok([read_one()?, read_one()?])
}

/// The bytes between a plane's frame and the second frame that can follow it.
pub(crate) const SECOND_FRAME_LEAD: [u8; 3] = [0, 1, 0];

/// The zero bytes between a plane's one frame and the kind of its trailer, and between its second
/// frame and that kind.
pub(crate) const PLANE_TRAILER_LEADS: [usize; 2] = [3, 1];

/// The kind (a u32 from `2` to `4`) of the plane trailer that stands behind `lead` zero bytes at
/// `at`, and where the kind ends.
pub(crate) fn plane_trailer(bytes: &[u8], at: usize, lead: usize) -> Option<(u32, usize)> {
    let kind_at = at.checked_add(lead)?;
    let zeros = bytes.get(at..kind_at)?.iter().all(|&byte| byte == 0);
    let kind = View::u32_le_at(bytes, kind_at)?;
    let end = kind_at.checked_add(4)?;
    (zeros && (2..=4).contains(&kind)).then_some((kind, end))
}

#[cfg(test)]
mod tests;
