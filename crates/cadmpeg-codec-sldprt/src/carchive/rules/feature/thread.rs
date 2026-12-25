//! The bytes that can end a thread feature (`moSweepThread_c`) after its last object.

use super::f64s;
use crate::carchive::reader::{Reader, Res, V};

/// The zero bytes between a thread's last object and the point that can end its stream.
const END_POINT_LEAD: usize = 10;

/// The reading of the bytes after a thread's last object as a point.
pub(super) const END_POINT_ASSUMED: &str = "a thread feature that ends its stream writes ten zero bytes, a nonzero point (three f64) and zero bytes to the end of the stream after its last object";

/// Where the point starts that a thread can write after its last object: [`END_POINT_LEAD`] zero
/// bytes, three f64 that are not all zero and zero bytes up to the end of the stream.
pub(super) fn end_point_at(r: &Reader<'_>) -> Option<usize> {
    let at = r.p + END_POINT_LEAD;
    let end = at + 3 * 8;
    (end <= r.len()
        && r.zeros(r.p, END_POINT_LEAD)
        && !r.zeros(at, end - at)
        && r.zeros(end, r.len() - end))
    .then_some(at)
}

/// The point that can end a thread's stream, read to the end of the stream and charged as a
/// layout assumption, or `V::None` where the bytes after the last object do not have its form.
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

/// The bytes from the threads on one millimetre of a cosmetic thread to its first string: that f64,
/// an f64, the diameter in millimetres, a zero byte and an f64.
const THREAD_VALUES: usize = 33;

/// The threads on one millimetre of the cosmetic thread whose first string stands at `strings`, after
/// u32 `1`.
pub(super) fn per_mm(r: &Reader<'_>, strings: usize) -> Option<f64> {
    let at = strings
        .checked_sub(THREAD_VALUES)
        .filter(|at| *at >= r.p + 4)?;
    let positive = |at: usize| {
        r.pf64(at)
            .ok()
            .filter(|value| value.is_finite() && *value > 0.0)
    };
    positive(at + 16)?;
    (r.pu32(at - 4).ok()? == 1 && r.zeros(at + 24, 1))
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
