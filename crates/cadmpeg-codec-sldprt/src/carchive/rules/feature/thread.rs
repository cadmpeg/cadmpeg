//! The bytes that can end a thread feature (`moSweepThread_c`) after its last object.

use super::super::super::reader::Reader;

/// The zero bytes between a thread's last object and the point that can end its stream.
const END_POINT_LEAD: usize = 10;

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
