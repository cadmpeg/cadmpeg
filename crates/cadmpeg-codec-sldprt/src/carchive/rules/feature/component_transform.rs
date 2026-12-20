//! Component transforms: the in-context component frames that a reference or a plane writes.

use super::ref_plane::{
    PLANE_FRAME_LEAD_VALUES, PLANE_GEOM_FACE_REACH, PLANE_GEOM_LEAD, PLANE_GEOM_TRANSFORM_VALUES,
    PLANE_TRANSFORM_TAIL_ZEROS,
};
use super::{f64s, geo_end_found, geo_frame, isver, list, next_object_within, objat};
use crate::carchive::reader::{bad, Reader, Res, V};

/// The transform block's length with its flag set or clear, from its u16 `1` to its scale.
fn transform_len(flag: u8) -> usize {
    3 + 8 * if flag != 0 {
        PLANE_GEOM_TRANSFORM_VALUES
    } else {
        3
    } + 8
}

/// Whether a component-transform block stands after zero bytes at `at`: u32 `1` and two or three
/// u32, or one u32 alone, then two transforms (u16 `1`, a flag byte `0` or `1`, the values and a scale f64 `1`), the
/// second after a zero byte.
pub(crate) fn component_transforms_at(r: &Reader<'_>, at: usize) -> bool {
    component_transforms_words(r, at).is_some()
}

/// The position of a component-transform block's first u32 at or after zero bytes at `at`, and the
/// count of u32 (none, two or three) between it and the first transform.
fn component_transforms_words(r: &Reader<'_>, at: usize) -> Option<(usize, usize)> {
    let mut q = at;
    while q < at + PLANE_GEOM_LEAD && r.zeros(q, 1) {
        q += 1;
    }
    if r.eq(q, &[1, 0, 0, 0]) {
        if let Some(words) = [2, 3]
            .into_iter()
            .find(|&words| transforms_at(r, q + 4 + 4 * words))
        {
            return Some((q, words));
        }
    }
    // One u32 alone before the transforms.
    transforms_at(r, q + 4).then_some((q, 0))
}

/// The end of a component-transform block at `at`, after its closing f64.
pub(crate) fn component_transform_pair_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let (q, words) = component_transforms_words(r, at)?;
    let mut end = q + 4 + 4 * words;
    for lead in [0, 1] {
        end += lead;
        end += transform_len(r.byte(end + 2).ok()?);
    }
    Some(end + 8)
}

/// Whether two transforms (the second after a zero byte) stand at `q`.
fn transforms_at(r: &Reader<'_>, mut q: usize) -> bool {
    for lead in [0, 1] {
        q += lead;
        let Ok(flag) = r.byte(q + 2) else {
            return false;
        };
        if !r.eq(q, &[1, 0]) || flag > 1 {
            return false;
        }
        q += transform_len(flag);
        if !r.pf64(q - 8).is_ok_and(|v| v == 1.0) {
            return false;
        }
    }
    true
}

/// A component-transform block (see [`component_transforms_at`]), an f64 and the face geometry
/// that follows, as in the in-context form.
pub(crate) fn component_transforms(r: &mut Reader<'_>) -> Res<V> {
    let mut n = component_transform_pair(r)?;
    if geo_end_found(r, r.p, r.p + PLANE_GEOM_FACE_REACH) {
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
        let flag = r.u8()?;
        let frame = f64s(r, if flag != 0 { 12 } else { 3 })?;
        r.f64()?;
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
        n.set("geometry", V::Bytes(r.slice(r.p, next - r.p).to_vec()));
        r.p = next;
    }
    Ok(n)
}

/// The bytes of a transform tail before its face frame: a zero byte, four
/// u32, the version and twelve zero bytes.
const TRANSFORM_TAIL_LEN: usize = 1 + 16 + 4 + PLANE_TRANSFORM_TAIL_ZEROS;

/// Whether a face frame after component transforms stands at `at`: the
/// transform tail, ten f64 (a box, a point and a normal), a flag byte,
/// twelve or three f64, f64 `1`, a flag byte and three f64, then an object.
pub(super) fn transform_face_frame_at(r: &Reader<'_>, at: usize) -> bool {
    if !(r.zeros(at, 1) && isver(r, at + 17) && r.zeros(at + 21, PLANE_TRANSFORM_TAIL_ZEROS)) {
        return false;
    }
    let flag_at = at + TRANSFORM_TAIL_LEN + 8 * PLANE_FRAME_LEAD_VALUES;
    let Ok(flag) = r.byte(flag_at) else {
        return false;
    };
    let scale_at = flag_at + 1 + 8 * if flag != 0 { 12 } else { 3 };
    let point_flag_at = scale_at + 8;
    flag <= 1
        && r.pf64(scale_at).is_ok_and(|v| v == 1.0)
        && r.byte(point_flag_at).is_ok_and(|f| f <= 1)
        && objat(r, point_flag_at + 1 + 8 * 3)
}

/// How far the face geometry after component transforms reaches.
const TRANSFORM_GEOMETRY_REACH: usize = 2048;

/// A component-transform block (see [`component_transforms_at`]) and its closing f64.
pub(crate) fn component_transform_pair(r: &mut Reader<'_>) -> Res<V> {
    let Some((at, count)) = component_transforms_words(r, r.p) else {
        return Err(bad(format!("component transforms at +{}", r.p)));
    };
    r.p = at;
    let head = r.u32()?;
    let words = (0..count)
        .map(|_| r.u32().map(V::from))
        .collect::<Res<Vec<_>>>()?;
    let mut transforms = Vec::new();
    for lead in [0, 1] {
        r.skip(lead + 2);
        let flag = r.u8()?;
        let values = f64s(
            r,
            if flag != 0 {
                PLANE_GEOM_TRANSFORM_VALUES
            } else {
                3
            },
        )?;
        r.f64()?;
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
