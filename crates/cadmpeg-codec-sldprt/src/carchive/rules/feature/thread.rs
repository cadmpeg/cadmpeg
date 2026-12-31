//! The bytes that can end a thread feature (`moSweepThread_c`) after its last object.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::f64s;
use crate::carchive::reader::{Reader, Res, V};

const END_POINT_LEAD: usize = 10;

pub(super) const END_POINT_ASSUMED: &str = "a thread feature that ends its stream writes ten zero bytes, a nonzero point (three f64) and zero bytes to the end of the stream after its last object";

/// Where the point starts that a thread can write after its last object: [`END_POINT_LEAD`] zero
/// bytes, three f64 that are not all zero and zero bytes up to the end of the stream.
pub(super) fn end_point_at(r: &Reader<'_>) -> Option<usize> {
    const POINT_BYTES: usize = 3 * 8;
    let at = r.p.checked_add(END_POINT_LEAD)?;
    let end = at.checked_add(POINT_BYTES)?;
    let tail = r.len().checked_sub(end)?;
    (r.zeros(r.p, END_POINT_LEAD) && !r.zeros(at, POINT_BYTES) && r.zeros(end, tail)).then_some(at)
}

pub(super) fn end_point(r: &mut Reader<'_>) -> Res<V> {
    let Some(at) = end_point_at(r) else {
        return Ok(V::None);
    };
    r.layout_assumptions.push(END_POINT_ASSUMED.to_owned());
    r.p = at;
    let point = V::List(f64s(r, 3)?);
    r.p = r.len();
    Ok(point)
}

const THREAD_VALUES: usize = 33;

/// The threads on one millimetre of the cosmetic thread whose first string stands at `strings`, after
/// u32 `1`.
pub(super) fn per_mm(r: &Reader<'_>, strings: usize) -> Option<f64> {
    let min_at = r.p.checked_add(4)?;
    let at = strings
        .checked_sub(THREAD_VALUES)
        .filter(|at| *at >= min_at)?;
    let positive = |at: usize| {
        r.pf64(at)
            .ok()
            .filter(|value| value.is_finite() && *value > 0.0)
    };
    positive(at.checked_add(16)?)?;
    (r.pu32(at.checked_sub(4)?).ok()? == 1 && r.zeros(at.checked_add(24)?, 1))
        .then(|| positive(at))
        .flatten()
}

#[cfg(test)]
mod value_tests {
    use super::per_mm;
    use crate::test_support::carchive::read_with;

    #[test]
    fn the_threads_on_a_millimetre_stand_before_the_strings() {
        let read = |one: u32, per: f64, diameter: f64| {
            let mut bytes = vec![0; 8];
            bytes.extend(one.to_le_bytes());
            bytes.extend([per, 12.0, diameter].map(f64::to_le_bytes).concat());
            bytes.push(0);
            bytes.extend(0.0127_f64.to_le_bytes());
            let strings = bytes.len();
            read_with(&bytes, None, |reader| per_mm(reader, strings))
        };
        assert_eq!(read(1, 0.5, 14.0), Some(0.5));
        assert_eq!(read(0, 0.5, 14.0), None);
        assert_eq!(read(1, 0.0, 14.0), None);
        assert_eq!(read(1, f64::NAN, 14.0), None);
        assert_eq!(read(1, 0.5, 0.0), None);
        assert_eq!(read_with(&[0; 20], None, |reader| per_mm(reader, 20)), None);
    }
}
