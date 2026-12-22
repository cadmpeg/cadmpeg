//! Axis tails (the record around an axis's seven f64) and reference points placed by two
//! references.

use super::dimension::DISPLAY;
use super::{
    f64s, isclass, list, next_named_object, next_object_within, objat, two_handle_at, M12345,
    TWO_HANDLE_RUN,
};
use crate::carchive::reader::{bad, Reader, Res, V};
use crate::layout::axis_tail_version_15000_prefix as tail_prefix;
use crate::layout::revolution_line_reference_record_tail as record_tail;

/// How far an axis tail's direction may lie from unit length.
const EPS_AXIS_TAIL_UNIT: f64 = 1e-9;

/// The bytes of an axis's seven f64.
const AXIS_VALUES: usize = 56;
/// How far before an axis's values its reference's -12345 run can end.
const AXIS_HANDLE_BACK: usize = 64;
/// The bytes from the end of that run to the axis's values: u32 `0`, the
/// version word and twenty zero bytes.
const AXIS_HANDLE_TAIL: usize = 28;

/// The zero bytes after the version of an axis's two-value handle block.
const AXIS_TWO_HANDLE_ZEROS: usize = 12;
/// The shorter zero run after the version of an axis's two-value handle
/// block.
const AXIS_TWO_HANDLE_NARROW_ZEROS: usize = 8;

/// The zero bytes of an axis's two-value handle block that its reference can leave unread.
const AXIS_TWO_HANDLE_REST: usize = 4;
/// The bytes from the start of that block's run to those zero bytes: the run, u32 `0`, the version
/// and twelve zero bytes.
const AXIS_TWO_HANDLE_BACK: usize = 28;

/// `axistail`.
pub(crate) fn axistail(r: &mut Reader<'_>) -> Res<V> {
    if (r.p >= tail_prefix::LEN
        && r.pu32(r.p - tail_prefix::LEN + tail_prefix::VERSION)
            .is_ok_and(|version| version == tail_prefix::VERSION_VALUE)
        && r.eq(
            r.p - tail_prefix::LEN + tail_prefix::ZEROS,
            &tail_prefix::ZEROS_VALUE,
        )
        && unit_direction_at(r, r.p + record_tail::DIRECTION)
        && r.eq(r.p + record_tail::ZERO, &record_tail::ZERO_VALUE))
        || framed_axis_tail(r)
    {
        return axis_values(r);
    }
    if r.p >= 8 && r.ffs(r.p - 8, 4) && r.zeros(r.p - 4, 8) && !r.zeros(r.p + 4, 8) {
        r.skip(4);
        return axis_values(r);
    }
    let mut z = 0;
    while r.byte(r.p + z)? == 0 {
        z += 1;
    }
    if !r.eq(r.p + z, &[1, 0, 0, 0, 0, 0, 0, 0]) {
        // The reference held its handle block: zero bytes, then the axis.
        let from = r.p.max(AXIS_HANDLE_BACK) - AXIS_HANDLE_BACK;
        let start = r
            .find(&M12345[..12], from, r.p + z)
            .map(|at| at + 12 + AXIS_HANDLE_TAIL)
            .filter(|&start| start >= r.p && r.zeros(r.p, start - r.p));
        if let Some(k) = start
            .map(|start| start - r.p)
            .filter(|&k| r.byte(r.p + k + AXIS_VALUES).is_ok_and(|b| b == 0))
        {
            r.skip(k);
            let ax = f64s(r, 7)?;
            r.skip(1);
            return Ok(list(ax));
        }
    }
    if r.zeros(r.p, AXIS_TWO_HANDLE_REST)
        && r.p
            .checked_sub(AXIS_TWO_HANDLE_BACK)
            .is_some_and(|run| two_handle_at(r, run))
        && tail_at(r, r.p + AXIS_TWO_HANDLE_REST)
    {
        // The reference held its handle block with two i32 -12345 up to its last four zero bytes.
        r.skip(AXIS_TWO_HANDLE_REST);
        return axis_values(r);
    }
    r.skip(z);
    r.expect_bytes(&[1, 0, 0, 0, 0, 0, 0, 0], "axis 1 0")?;
    r.u32()?;
    if !r.zeros(r.p, 12) && r.zeros(r.p, 4) && r.zeros(r.p + 8, 4) {
        // A u32 between two zero words.
        r.skip(4);
        r.u32()?;
        r.skip(4);
    } else {
        r.expect_zeros(12, "axis 12 zero")?;
    }
    if two_handle_at(r, r.p) {
        r.skip(TWO_HANDLE_RUN);
        r.u32()?;
        let wide = AXIS_TWO_HANDLE_ZEROS + 4;
        if r.zeros(r.p, wide)
            && !r.zeros(r.p + wide, 8)
            && r.byte(r.p + wide + AXIS_VALUES).is_ok_and(|b| b == 0)
        {
            // Sixteen zero bytes after the version.
            r.skip(4);
        } else if r.zeros(r.p, AXIS_TWO_HANDLE_NARROW_ZEROS)
            && tail_at(r, r.p + AXIS_TWO_HANDLE_NARROW_ZEROS)
        {
            // Eight zero bytes after the version.
            r.skip(AXIS_TWO_HANDLE_NARROW_ZEROS);
            return axis_values(r);
        }
        r.expect_zeros(AXIS_TWO_HANDLE_ZEROS, "axis 12 zero after the version")?;
    } else {
        let mut m = M12345.to_vec();
        m.extend_from_slice(&[0; 4]);
        r.expect_bytes(&m, "axis -12345")?;
        r.u32()?;
        if r.ffs(r.p + 12, 4) {
            let mut x = vec![0; 12];
            x.extend_from_slice(&[0xff; 4]);
            x.extend_from_slice(&[0; 8]);
            r.expect_bytes(&x, "axis -1")?;
        } else {
            r.expect_zeros(20, "axis 20 zero")?;
        }
    }
    axis_values(r)
}

/// Whether a reference's tail at the reader's position writes an axis in the
/// record form without the version prefix: a positive scalar, a point, a unit
/// direction, the end byte, then an object, or a circular pattern's flag byte
/// and its display objects.
pub(super) fn framed_axis_tail(r: &Reader<'_>) -> bool {
    let zeros = tail_prefix::ZEROS_VALUE.len();
    r.p.checked_sub(zeros).is_some_and(|at| r.zeros(at, zeros))
        && tail_at(r, r.p)
        && (objat(r, r.p + record_tail::LEN)
            || (r
                .open
                .last()
                .is_some_and(|(class, _)| &**class == "moCirPattern_c")
                && r.byte(r.p + record_tail::LEN).is_ok_and(|flag| flag <= 1)
                && isclass(r, r.p + record_tail::LEN + 1, DISPLAY).unwrap_or(false)))
}

/// Whether the seven f64 at `at` are a positive length, a finite point and a
/// unit direction, followed by a zero byte.
pub(super) fn tail_at(r: &Reader<'_>, at: usize) -> bool {
    r.pf64(at + record_tail::LENGTH)
        .is_ok_and(|value| value.is_finite() && value > 0.0)
        && (0..3).all(|index| {
            r.pf64(at + record_tail::POINT + 8 * index)
                .is_ok_and(f64::is_finite)
        })
        && unit_direction_at(r, at + record_tail::DIRECTION)
        && r.eq(at + record_tail::ZERO, &record_tail::ZERO_VALUE)
}

/// The seven f64 of an axis and the zero byte after them.
fn axis_values(r: &mut Reader<'_>) -> Res<V> {
    let mut ax = Vec::new();
    for _ in 0..7 {
        ax.push(V::from(r.f64()?));
    }
    r.expect_bytes(&record_tail::ZERO_VALUE, "axis u8 0")?;
    Ok(V::List(ax))
}

/// Whether the three f64 at `at` are a unit direction.
fn unit_direction_at(r: &Reader<'_>, at: usize) -> bool {
    let mut square = 0.0;
    for index in 0..3 {
        let Ok(value) = r.pf64(at + 8 * index) else {
            return false;
        };
        square += value * value;
    }
    (square - 1.0).abs() <= EPS_AXIS_TAIL_UNIT
}

/// How far the second reference and the next named feature can stand.
const TWO_REFERENCE_REACH: usize = 4096;

/// `moTwoAxisRefPointData_c` (two axes), `moAxisSurfaceRefPointData_c` (an axis and a surface): the
/// first reference and its values, then the second reference and its values up to the next named
/// feature.
pub(crate) fn tworefpoint(r: &mut Reader<'_>) -> Res<V> {
    let first = r.ptr(None)?;
    let Some(second_at) = next_object_within(r, r.p, TWO_REFERENCE_REACH)? else {
        return Err(bad(format!(
            "two-reference point second reference at +{}",
            r.p
        )));
    };
    let first_values = r.slice(r.p, second_at - r.p).to_vec();
    r.p = second_at;
    let second = r.ptr(None)?;
    let Some(next) = next_named_object(r, r.p, TWO_REFERENCE_REACH)? else {
        return Err(bad(format!("two-reference point end at +{}", r.p)));
    };
    let second_values = r.slice(r.p, next - r.p).to_vec();
    r.p = next;
    Ok(V::map([
        ("first", V::from(first)),
        ("first_values", V::Bytes(first_values)),
        ("second", V::from(second)),
        ("second_values", V::Bytes(second_values)),
    ]))
}
