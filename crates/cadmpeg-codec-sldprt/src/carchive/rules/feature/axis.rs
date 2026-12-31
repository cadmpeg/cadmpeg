//! Axis tails (the record around an axis's seven f64) and reference points placed by two
//! references.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::dimension::DISPLAY;
use super::{
    f64s, isclass, list, next_named_object, next_object_within, objat, two_handle_at, M12345,
    TWO_HANDLE_RUN,
};
use crate::axis_tail::{unit_direction, AxisTail};
use crate::carchive::reader::{bad, Reader, Res, V};
use crate::carchive::rules::refs::handle_run;
use crate::layout::axis_tail_version_15000_prefix as tail_prefix;
use crate::layout::revolution_line_reference_record_tail as record_tail;

/// The bytes of an axis's seven f64.
const AXIS_VALUES: usize = 56;
const AXIS_HANDLE_BACK: usize = 64;
/// The bytes from the end of that run to the axis's values: u32 `0`, the
/// version word and twenty zero bytes.
const AXIS_HANDLE_TAIL: usize = 28;

const AXIS_TWO_HANDLE_ZEROS: usize = 12;
const AXIS_TWO_HANDLE_NARROW_ZEROS: usize = 8;

const AXIS_TWO_HANDLE_REST: usize = 4;
/// The bytes from the start of that block's run to those zero bytes: the run, u32 `0`, the version
/// and twelve zero bytes.
const AXIS_TWO_HANDLE_BACK: usize = 28;

pub(crate) fn axistail(r: &mut Reader<'_>) -> Res<V> {
    const AXIS_HANDLE_START_OFF: usize = 12 + AXIS_HANDLE_TAIL;
    const AXIS_TWO_HANDLE_WIDE: usize = AXIS_TWO_HANDLE_ZEROS + 4;

    let version_prefix = r.p.checked_sub(tail_prefix::LEN).is_some_and(|base| {
        base.checked_add(tail_prefix::VERSION).is_some_and(|at| {
            r.pu32(at)
                .is_ok_and(|version| version == tail_prefix::VERSION_VALUE)
        }) && base
            .checked_add(tail_prefix::ZEROS)
            .is_some_and(|at| r.eq(at, &tail_prefix::ZEROS_VALUE))
            && unit_direction(r.slice(r.p, record_tail::LEN), record_tail::DIRECTION).is_some()
            && r.p
                .checked_add(record_tail::ZERO)
                .is_some_and(|at| r.eq(at, &record_tail::ZERO_VALUE))
    });
    if version_prefix || framed_axis_tail(r) {
        return axis_values(r);
    }
    if let (Some(back8), Some(back4), Some(fwd4)) =
        (r.p.checked_sub(8), r.p.checked_sub(4), r.p.checked_add(4))
    {
        if r.ffs(back8, 4) && r.zeros(back4, 8) && !r.zeros(fwd4, 8) {
            r.skip(4);
            return axis_values(r);
        }
    }
    let z = r.zero_run(r.p, usize::MAX);
    if let Some(z_at) = r.p.checked_add(z) {
        if !r.eq(z_at, &[1, 0, 0, 0, 0, 0, 0, 0]) {
            // The reference held its handle block: zero bytes, then the axis.
            let found = match r.p.checked_sub(AXIS_HANDLE_BACK) {
                Some(from) => r.find(&M12345[..12], from, z_at),
                None => r.find(&M12345[..12], 0, z_at),
            };
            let start = found
                .and_then(|at| at.checked_add(AXIS_HANDLE_START_OFF))
                .and_then(|start| start.checked_sub(r.p))
                .filter(|&k| r.zeros(r.p, k));
            if let Some(k) = start.filter(|&k| {
                r.p.checked_add(k)
                    .and_then(|at| at.checked_add(AXIS_VALUES))
                    .is_some_and(|at| r.byte(at).is_ok_and(|b| b == 0))
            }) {
                r.skip(k);
                let ax = f64s(r, 7)?;
                r.skip(1);
                return Ok(list(ax));
            }
        }
    }
    if r.zeros(r.p, AXIS_TWO_HANDLE_REST)
        && r.p
            .checked_sub(AXIS_TWO_HANDLE_BACK)
            .is_some_and(|run| two_handle_at(r, run))
        && r.p
            .checked_add(AXIS_TWO_HANDLE_REST)
            .is_some_and(|at| tail_at(r, at))
    {
        // The reference held its handle block with two i32 -12345 up to its last four zero bytes.
        r.skip(AXIS_TWO_HANDLE_REST);
        return axis_values(r);
    }
    r.skip(z);
    r.expect_bytes(&[1, 0, 0, 0, 0, 0, 0, 0], "axis 1 0")?;
    r.u32()?;
    if !r.zeros(r.p, 12) && r.zeros(r.p, 4) && r.p.checked_add(8).is_some_and(|at| r.zeros(at, 4)) {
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
        if r.zeros(r.p, AXIS_TWO_HANDLE_WIDE)
            && r.p.checked_add(AXIS_TWO_HANDLE_WIDE).is_some_and(|at| {
                !r.zeros(at, 8)
                    && at
                        .checked_add(AXIS_VALUES)
                        .is_some_and(|b_at| r.byte(b_at).is_ok_and(|b| b == 0))
            })
        {
            // Sixteen zero bytes after the version.
            r.skip(4);
        } else if r.zeros(r.p, AXIS_TWO_HANDLE_NARROW_ZEROS)
            && r.p
                .checked_add(AXIS_TWO_HANDLE_NARROW_ZEROS)
                .is_some_and(|at| tail_at(r, at))
        {
            // Eight zero bytes after the version.
            r.skip(AXIS_TWO_HANDLE_NARROW_ZEROS);
            return axis_values(r);
        }
        r.expect_zeros(AXIS_TWO_HANDLE_ZEROS, "axis 12 zero after the version")?;
    } else {
        handle_run(r)?;
        r.expect_zeros(8, "axis 8 zero after the handle run")?;
    }
    axis_values(r)
}

/// Whether a reference's tail at the reader's position writes an axis in the
/// record form without the version prefix: a positive scalar, a point, a unit
/// direction, the end byte, then an object, or a circular pattern's flag byte
/// and its display objects.
pub(super) fn framed_axis_tail(r: &Reader<'_>) -> bool {
    let zeros = tail_prefix::ZEROS_VALUE.len();
    let Some(after) = r.p.checked_add(record_tail::LEN) else {
        return false;
    };
    let Some(after_flag) = after.checked_add(1) else {
        return false;
    };
    r.p.checked_sub(zeros).is_some_and(|at| r.zeros(at, zeros))
        && tail_at(r, r.p)
        && (objat(r, after)
            || (r
                .open
                .last()
                .is_some_and(|(class, _)| &**class == "moCirPattern_c")
                && r.byte(after).is_ok_and(|flag| flag <= 1)
                && isclass(r, after_flag, DISPLAY).unwrap_or(false)))
}

/// Whether the seven f64 at `at` are a positive length, a finite point and a
/// unit direction, followed by a zero byte.
pub(super) fn tail_at(r: &Reader<'_>, at: usize) -> bool {
    AxisTail::at(r.slice(at, record_tail::LEN), 0).is_some()
        && at
            .checked_add(record_tail::ZERO)
            .is_some_and(|z_at| r.eq(z_at, &record_tail::ZERO_VALUE))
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
    let first_len = second_at
        .checked_sub(r.p)
        .ok_or_else(|| bad(format!("two-reference point second reference at +{}", r.p)))?;
    let first_values = r.slice(r.p, first_len).to_vec();
    r.jump(second_at)?;
    let second = r.ptr(None)?;
    let Some(next) = next_named_object(r, r.p, TWO_REFERENCE_REACH)? else {
        return Err(bad(format!("two-reference point end at +{}", r.p)));
    };
    let second_len = next
        .checked_sub(r.p)
        .ok_or_else(|| bad(format!("two-reference point end at +{}", r.p)))?;
    let second_values = r.slice(r.p, second_len).to_vec();
    r.jump(next)?;
    Ok(V::map([
        ("first", V::from(first)),
        ("first_values", V::Bytes(first_values)),
        ("second", V::from(second)),
        ("second_values", V::Bytes(second_values)),
    ]))
}
