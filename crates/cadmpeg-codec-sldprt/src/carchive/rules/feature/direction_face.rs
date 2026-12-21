//! The face plane a direction specification's reference can write after itself.

use super::super::super::reader::{Reader, Res};
use super::{next_named_object, next_object_within, M12345};

/// The words before the face's handle block: u16 `0`, u32 `1` and u32 `0`.
const FACE_HEAD: [u8; 10] = [0, 0, 1, 0, 0, 0, 0, 0, 0, 0];
/// How far the handle block's -12345 run can stand after those words.
const FACE_RUN_REACH: usize = 40;
/// The bytes from the end of that run to the box: u32 `0`, the version, twelve zero bytes and
/// i32 `-1`.
const RUN_TO_BOX: usize = 4 + 4 + 12 + 4;
/// The bytes from the box to the frame's flag byte: the box (four f64), a point and a normal.
const BOX_TO_FLAG: usize = 10 * 8;
/// How far the next named feature can stand after the frame's f64 `1`.
const NAMED_REACH: usize = 64;

/// Where the next named feature stands when a direction specification's reference is followed at
/// the reader's position by its face plane: u16 `0`, u32 `1`, u32 `0`, an identifier and words up
/// to the face's handle block (the -12345 run, u32 `0`, the version, twelve zero bytes and i32
/// `-1`), the box, a point and a normal, a flag byte, twelve f64 (three when the flag is `0`),
/// f64 `1`, then values up to the next named feature.
pub(super) fn face_plane_end(r: &Reader<'_>) -> Res<Option<usize>> {
    if !r.eq(r.p, &FACE_HEAD) {
        return Ok(None);
    }
    let Some(run) = r.find(&M12345, r.p + FACE_HEAD.len(), r.p + FACE_RUN_REACH) else {
        return Ok(None);
    };
    let box_at = run + M12345.len() + RUN_TO_BOX;
    let flag_at = box_at + BOX_TO_FLAG;
    let Ok(flag) = r.byte(flag_at) else {
        return Ok(None);
    };
    if !r.ffs(box_at - 4, 4) || flag > 1 {
        return Ok(None);
    }
    let scale = flag_at + 1 + 8 * if flag == 1 { 12 } else { 3 };
    if !r.pf64(scale).is_ok_and(|v| v == 1.0) {
        return Ok(None);
    }
    let Some(next) = next_object_within(r, scale + 8, NAMED_REACH)? else {
        return Ok(None);
    };
    Ok((next_named_object(r, next, 1)? == Some(next)).then_some(next))
}

#[cfg(test)]
mod tests;
