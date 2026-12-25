//! The bytes that can end a thread feature (`moSweepThread_c`) after its last object.

use super::f64s;
use crate::carchive::reader::{Reader, Res, V};

const END_POINT_LEAD: usize = 10;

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
