//! Component transforms: the in-context component frames that a reference or a plane writes.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::ref_plane::{
    PLANE_FRAME_LEAD_VALUES, PLANE_GEOM_FACE_REACH, PLANE_GEOM_LEAD, PLANE_TRANSFORM_TAIL_ZEROS,
};
use super::{f64s, geo_end_found, geo_frame, isver, list, next_object_within, objat};
use crate::carchive::reader::{bad, Reader, Res, V};
use crate::carchive::rules::frame::{frame, frame_end};

/// Whether a component-transform block stands after zero bytes at `at`: u32 `1` and two or three
/// u32, or one u32 alone, then two transforms (u16 `1`, a flag byte `0` or `1`, the values and a scale f64 `1`), the
/// second after a zero byte.
pub(crate) fn component_transforms_at(r: &Reader<'_>, at: usize) -> bool {
    component_transforms_words(r, at).is_some()
}

/// The position of a component-transform block's first u32 at or after zero bytes at `at`, the
/// count of u32 (none, two or three) between it and the first transform, and the end of the second
/// transform.
fn component_transforms_words(r: &Reader<'_>, at: usize) -> Option<(usize, usize, usize)> {
    let q = at.checked_add(r.zero_run(at, PLANE_GEOM_LEAD))?;
    let counted = r
        .eq(q, &[1, 0, 0, 0])
        .then(|| [2_usize, 3].into_iter())
        .into_iter()
        .flatten();
    let base = q.checked_add(4)?;
    // One u32 alone before the transforms.
    counted.chain([0_usize]).find_map(|words| {
        let start = base.checked_add(words.checked_mul(4)?)?;
        Some((q, words, transforms_end(r, start)?))
    })
}

pub(crate) fn component_transform_pair_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let (_, _, end) = component_transforms_words(r, at)?;
    end.checked_add(8)
}

/// Where two transforms at `q` (the second after a zero byte) end.
fn transforms_end(r: &Reader<'_>, q: usize) -> Option<usize> {
    [0_usize, 1].into_iter().try_fold(q, |q, lead| {
        let at = q.checked_add(lead)?;
        let frame = at.checked_add(2)?;
        r.eq(at, &[1, 0]).then(|| frame_end(r, frame)).flatten()
    })
}

pub(crate) fn component_transforms(r: &mut Reader<'_>) -> Res<V> {
    let mut n = component_transform_pair(r)?;
    if r.p
        .checked_add(PLANE_GEOM_FACE_REACH)
        .is_some_and(|end| geo_end_found(r, r.p, end))
    {
        geo_frame(r, PLANE_GEOM_FACE_REACH)?;
    } else if transform_face_frame_at(r, r.p) {
        r.skip(1);
        let words = (0..4)
            .map(|_| r.u32().map(V::from))
            .collect::<Res<Vec<_>>>()?;
        let version = r.u32()?;
        r.expect_zeros(
            PLANE_TRANSFORM_TAIL_ZEROS,
            "transform face frame zero bytes",
        )?;
        let lead = f64s(r, PLANE_FRAME_LEAD_VALUES)?;
        let frame = frame(r, "transform face frame")?;
        let point_flag = r.u8()?;
        let point = f64s(r, 3)?;
        n.set("words", V::List(words));
        n.set("version", V::from(version));
        n.set("lead", list(lead));
        n.set("frame", list(frame));
        n.set("point_flag", V::from(point_flag));
        n.set("point", list(point));
    } else {
        let Some(next) = next_object_within(r, r.p, TRANSFORM_GEOMETRY_REACH)? else {
            return Err(bad(format!("component transforms: no trailer at +{}", r.p)));
        };
        let len = next
            .checked_sub(r.p)
            .ok_or_else(|| bad(format!("component transforms: no trailer at +{}", r.p)))?;
        n.set("geometry", V::Bytes(r.slice(r.p, len).to_vec()));
        r.jump(next)?;
    }
    Ok(n)
}

/// The bytes of a transform tail before its face frame: a zero byte, four
/// u32, the version and twelve zero bytes.
const TRANSFORM_TAIL_LEN: usize = 1 + 16 + 4 + PLANE_TRANSFORM_TAIL_ZEROS;
const TRANSFORM_FRAME_LEAD_BYTES: usize = 8 * PLANE_FRAME_LEAD_VALUES;
const TRANSFORM_POINT_BYTES: usize = 1 + 8 * 3;

/// Whether a face frame after component transforms stands at `at`: the
/// transform tail, ten f64 (a box, a point and a normal), a flag byte,
/// twelve or three f64, f64 `1`, a flag byte and three f64, then an object.
pub(super) fn transform_face_frame_at(r: &Reader<'_>, at: usize) -> bool {
    let (Some(ver_at), Some(zeros_at), Some(flag_at)) = (
        at.checked_add(17),
        at.checked_add(21),
        at.checked_add(TRANSFORM_TAIL_LEN)
            .and_then(|p| p.checked_add(TRANSFORM_FRAME_LEAD_BYTES)),
    ) else {
        return false;
    };
    if !(r.zeros(at, 1) && isver(r, ver_at) && r.zeros(zeros_at, PLANE_TRANSFORM_TAIL_ZEROS)) {
        return false;
    }
    let Some(point_flag_at) = frame_end(r, flag_at) else {
        return false;
    };
    let Some(obj_at) = point_flag_at.checked_add(TRANSFORM_POINT_BYTES) else {
        return false;
    };
    r.byte(point_flag_at).is_ok_and(|f| f <= 1) && objat(r, obj_at)
}

const TRANSFORM_GEOMETRY_REACH: usize = 2048;

pub(crate) fn component_transform_pair(r: &mut Reader<'_>) -> Res<V> {
    let Some((at, count, _)) = component_transforms_words(r, r.p) else {
        return Err(bad(format!("component transforms at +{}", r.p)));
    };
    r.p = at;
    let head = r.u32()?;
    let words = (0..count)
        .map(|_| r.u32().map(V::from))
        .collect::<Res<Vec<_>>>()?;
    let mut transforms = Vec::new();
    for lead in [0_usize, 1] {
        r.skip(lead);
        r.skip(2);
        let flag = r.byte(r.p)?;
        let values = frame(r, "component transform")?;
        transforms.push(V::map([("flag", V::from(flag)), ("values", list(values))]));
    }
    let tail = r.f64()?;
    Ok(V::map([
        ("head", V::from(head)),
        ("words", V::List(words)),
        ("transforms", V::List(transforms)),
        ("tail", V::from(tail)),
    ]))
}
