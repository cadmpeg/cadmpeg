//! The reference dimension (`moRefDim2E_c`): its kind, identifier, type and body.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::reader::{bad, Reader, Res, V};
use super::feature::{before_named_string, f64s, isclass, objat, ver_or};
use super::frame::{frame, frame_end};
use super::with_flag;

use crate::layout::reference_dimension_prefix as ref_dim_prefix;
use crate::layout::reference_dimension_prefix_narrow as narrow_prefix;

const REF_DIM_LABEL_LEAD: usize = 20;

const REF_DIM_LABEL_REACH: usize = 512;

const REF_DIM_FRAME_FLAG: usize = ref_dim_prefix::FRAME_FLAG - ref_dim_prefix::ZEROS;

const REF_DIM_TAIL: usize = 11;

/// The bytes of a reference dimension's direction: three f64.
const REF_DIM_DIRECTION: usize = 24;

const UNIT_TOLERANCE: f64 = 1e-9;

/// The kind word of a reference dimension that writes its parameter in place.
const OWN_PARAMETER_KIND: u32 = 1;

const OWN_PARAMETER: &[&str] = &["moLengthParameter_c", "moAngleParameter_c"];

/// The zero bytes between the object identifier and the frame flag of a reference dimension in a
/// file whose `swVersion` is below 10000.
const REF_DIM_ZEROS_BEFORE_10000: usize = narrow_prefix::FRAME_FLAG - narrow_prefix::ZEROS;

/// The zero bytes after the u32 `1` of a reference dimension that names no plane entity: a null
/// pointer and u32 `0`.
const REF_DIM_NO_ENTITY: usize = 6;

const PLANE_ENTITY: &[&str] = &["moDimPlaneEntTag_c"];

/// The first `swVersion` whose face reference takes in none of the zero bytes behind its trailer.
const FACE_TRAILER_VERSION: u32 = 14000;

/// `moDimPlaneEntTag_c`: u16 `1`, the face of a dimension of one entity, and eight zero bytes behind
/// the trailer of the face reference. That reference takes in all eight below `swVersion` 10000, and
/// four of them below [`FACE_TRAILER_VERSION`].
pub(crate) fn plane_entity(r: &mut Reader<'_>) -> Res<V> {
    r.expect_bytes(&1_u16.to_le_bytes(), "plane entity u16 1")?;
    let face = r.ptr(Some(&["moCompFace_c"]))?;
    let zeros = if before_named_string(r) {
        0
    } else if ver_or(r, u32::MAX) < FACE_TRAILER_VERSION {
        4
    } else {
        8
    };
    r.expect_zeros(zeros, "plane entity zero bytes")?;
    Ok(V::from(face))
}

/// Whether three f64 at `at` form a unit vector.
fn unit_vector_at(r: &Reader<'_>, at: usize) -> bool {
    let Ok(values) = (0_usize..3)
        .map(|i| {
            i.checked_mul(8)
                .and_then(|off| at.checked_add(off))
                .map_or_else(|| Err(bad("unit vector offset")), |off| r.pf64(off))
        })
        .collect::<Result<Vec<f64>, _>>()
    else {
        return false;
    };
    let [x, y, z] = values.as_slice() else {
        return false;
    };
    crate::axis_tail::unit_direction_within([*x, *y, *z], UNIT_TOLERANCE).is_some()
}

/// Whether `dimension` is a reference dimension that writes its parameter in place.
pub(crate) fn has_own_parameter(dimension: &V) -> bool {
    matches!(dimension.get("parameter"), V::Ptr(_))
}

/// A flag byte and, when it is `1`, a unit vector (three f64).
fn flagged_direction(r: &mut Reader<'_>) -> Res<V> {
    let at = r.p;
    match r.u8()? {
        0 => Ok(V::None),
        1 if unit_vector_at(r, r.p) => Ok(V::List(f64s(r, 3)?)),
        _ => Err(bad(format!("reference dimension direction at +{at}"))),
    }
}

/// The fields of a reference dimension after its kind when it writes its parameter in place: the
/// parameter up to the zero byte behind its value, a tolerance pointer, a u32 object identifier,
/// zero bytes, a frame, a zero byte, a direction and a second direction (each a flag byte and,
/// when that is `1`, three f64), u32 `1`, and a null pointer with u32 `0` or a plane entity with
/// u32 `1`.
fn own_parameter(r: &mut Reader<'_>, kind: u32) -> Res<V> {
    if kind != OWN_PARAMETER_KIND {
        return Err(bad(format!("reference dimension kind {kind} at +{}", r.p)));
    }
    let parameter = with_flag(
        r,
        |st| st.dimension.value_parameter,
        |st, value| st.dimension.value_parameter = value,
        true,
        |r| r.ptr(Some(OWN_PARAMETER)),
    )?;
    let tolerance = r.ptr(Some(&["moDimTolerance_c"]))?;
    let id = r.u32()?;
    let zeros = if before_named_string(r) {
        REF_DIM_ZEROS_BEFORE_10000
    } else {
        REF_DIM_FRAME_FLAG
    };
    r.expect_zeros(zeros, "reference dimension zero bytes")?;
    let placement = frame(r, "reference dimension frame")?;
    r.expect_zeros(1, "reference dimension u8 0")?;
    let direction = flagged_direction(r)?;
    let second = flagged_direction(r)?;
    r.expect_bytes(&1_u32.to_le_bytes(), "reference dimension u32 1")?;
    let entity = if isclass(r, r.p, PLANE_ENTITY)? {
        let entity = r.ptr(Some(PLANE_ENTITY))?;
        r.expect_bytes(&1_u32.to_le_bytes(), "reference dimension entity u32 1")?;
        V::from(entity)
    } else {
        r.expect_zeros(REF_DIM_NO_ENTITY, "reference dimension null entity")?;
        V::None
    };
    Ok(V::map([
        ("kind", V::from(kind)),
        ("parameter", V::from(parameter)),
        ("tolerance", V::from(tolerance)),
        ("id", V::from(id)),
        ("frame", V::List(placement)),
        ("direction", direction),
        ("second_direction", second),
        ("entity", entity),
    ]))
}

/// `moRefDim2E_c`: a dimension between two references. Three u32 words
/// (a kind, an identifier, a type; a u16 identifier and a `moDimTolerance_c` can stand in place of
/// the second), sixteen bytes, a flag byte, twelve f64
/// (a rotation and a translation) when the flag is `1` or else three f64,
/// a scale f64, a zero byte, a direction flag byte, three f64 when that
/// flag is `1`, and eleven bytes. A byte `1` and a second direction (three f64) can stand in
/// place of the first of those bytes. The sixteen bytes are fourteen below `swVersion` 10000. A
/// dimension of kind `1` writes its parameter in place of the first u16 of the second word
/// ([`own_parameter`]).
pub(crate) fn refdim(r: &mut Reader<'_>) -> Res<V> {
    let kind = r.u32()?;
    if isclass(r, r.p, OWN_PARAMETER)? {
        return own_parameter(r, kind);
    }
    let tol_at =
        r.p.checked_add(2)
            .ok_or_else(|| bad("reference dimension tolerance offset"))?;
    let (id, tolerance) = if isclass(r, tol_at, &["moDimTolerance_c"])? {
        // A u16 identifier and the dimension's tolerance object in place of u16 `0`.
        let id = u32::from(r.u16()?);
        (id, V::from(r.ptr(None)?))
    } else {
        (r.u32()?, V::None)
    };
    let ty = r.u32()?;
    if ty == 0
        && r.zeros(r.p, REF_DIM_LABEL_LEAD)
        && r.p
            .checked_add(REF_DIM_LABEL_LEAD)
            .is_some_and(|p| r.eq(p, &[1]))
        && r.p
            .checked_add(REF_DIM_LABEL_LEAD + 1)
            .is_some_and(|p| r.pf64(p).is_ok_and(|v| v == 1.0))
    {
        // Two labelled blocks (a flag byte, three f64 and empty names), an identifier and values
        // up to the next object.
        r.skip(REF_DIM_LABEL_LEAD + 1);
        let first = f64s(r, 3)?;
        r.cstring()?;
        r.cstring()?;
        r.expect_bytes(&[0, 1, 0, 0, 0, 1], "reference dimension label words")?;
        let second = f64s(r, 3)?;
        r.expect_zeros(6, "reference dimension label zero bytes")?;
        for _ in 0..3 {
            r.cstring()?;
        }
        r.expect_zeros(4, "reference dimension label u32 0")?;
        let label = r.u32()?;
        let reach_end =
            r.p.checked_add(REF_DIM_LABEL_REACH)
                .ok_or_else(|| bad("reference dimension label reach"))?;
        let Some(end) = (r.p..reach_end).find(|&q| objat(r, q)) else {
            return Err(bad(format!("reference dimension label values at +{}", r.p)));
        };
        let len = end
            .checked_sub(r.p)
            .ok_or_else(|| bad("reference dimension label length"))?;
        let values = r.slice(r.p, len).to_vec();
        r.jump(end)?;
        return Ok(V::map([
            ("kind", V::from(kind)),
            ("id", V::from(id)),
            ("type", V::from(ty)),
            ("first", V::List(first)),
            ("second", V::List(second)),
            ("label", V::from(label)),
            ("values", V::Bytes(values)),
        ]));
    }
    let body_len = |flag_at: usize| -> Option<usize> {
        let frame_start = r.p.checked_add(flag_at)?;
        let frame_stop = frame_end(r, frame_start)?;
        let direction_flag = frame_stop.checked_sub(r.p)?.checked_add(1)?;
        let dir_flag_at = r.p.checked_add(direction_flag)?;
        let direction = if r.eq(dir_flag_at, &[1]) {
            3_usize
        } else {
            0_usize
        };
        let tail_at = direction_flag
            .checked_add(1)?
            .checked_add(8_usize.checked_mul(direction)?)?;
        let tail_abs = r.p.checked_add(tail_at)?;
        let second = if direction == 3
            && r.eq(tail_abs, &[1])
            && tail_abs
                .checked_add(1 + REF_DIM_DIRECTION)
                .is_some_and(|p| r.eq(p, &[1]))
            && tail_abs
                .checked_add(1)
                .is_some_and(|p| unit_vector_at(r, p))
        {
            REF_DIM_DIRECTION
        } else {
            0
        };
        tail_at.checked_add(second)?.checked_add(REF_DIM_TAIL)
    };
    let ends_at_object = |len: &usize| {
        r.p.checked_add(*len)
            .is_some_and(|end| end == r.len() || objat(r, end))
    };
    // The frame flag stands after sixteen or seventeen bytes, or after fourteen below 10000.
    let near = body_len(REF_DIM_FRAME_FLAG);
    let early = (before_named_string(r) && r.zeros(r.p, REF_DIM_ZEROS_BEFORE_10000))
        .then(|| body_len(REF_DIM_ZEROS_BEFORE_10000))
        .flatten()
        .filter(ends_at_object);
    let len = if early.is_some() {
        early
    } else if near.as_ref().is_some_and(ends_at_object)
        || r.p
            .checked_add(REF_DIM_FRAME_FLAG)
            .is_none_or(|p| !r.zeros(p, 1))
    {
        near
    } else {
        body_len(REF_DIM_FRAME_FLAG + 1)
            .filter(ends_at_object)
            .or(near)
    };
    let Some(len) = len else {
        return Err(bad(format!("reference dimension frame at +{}", r.p)));
    };
    let body = r.slice(r.p, len).to_vec();
    r.skip(len);
    Ok(V::map([
        ("kind", V::from(kind)),
        ("id", V::from(id)),
        ("tolerance", tolerance),
        ("type", V::from(ty)),
        ("body", V::Bytes(body)),
    ]))
}

#[cfg(test)]
mod tests {
    use super::refdim;
    use crate::test_support::carchive::read_with;

    #[test]
    fn refdim_reads_16_and_17_zero_prefix_at_end_of_stream() {
        for (zeros, ver) in [(16_usize, 17_000_u32), (17_usize, 19_000_u32)] {
            let mut bytes = Vec::new();
            for word in [2_u32, 10, 20] {
                bytes.extend_from_slice(&word.to_le_bytes());
            }
            bytes.extend(vec![0_u8; zeros]);
            bytes.push(0); // frame_flag = 0 -> 3 f64 + scale 1.0
            for value in [1.0_f64, 2.0, 3.0, 1.0] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes.extend_from_slice(&[0, 1]); // direction flag = 1
            for value in [0.0_f64, 0.0, 1.0] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes.extend_from_slice(&[0, 1]);
            bytes.extend_from_slice(&[0; 9]); // 11-byte tail
            let end = read_with(&bytes, Some(ver), |r| refdim(r).map(|_| r.p));
            assert_eq!(end, Ok(bytes.len()), "zeros={zeros} ver={ver}");
        }
    }
}
