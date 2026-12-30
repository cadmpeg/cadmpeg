//! The face plane a direction specification's reference can write after itself.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::super::reader::{Reader, Res};
use super::super::frame::frame_end;
use super::super::refs::{handle_run_end, HANDLE_ONLY_LEAD};
use super::{next_named_object, next_object_within, M12345};

const FACE_RUN_REACH: usize = 40;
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
    if !r.eq(r.p, &HANDLE_ONLY_LEAD) {
        return Ok(None);
    }
    let Some(start) = r.p.checked_add(HANDLE_ONLY_LEAD.len()) else {
        return Ok(None);
    };
    let Some(limit) = r.p.checked_add(FACE_RUN_REACH) else {
        return Ok(None);
    };
    let Some(run) = r.find(&M12345, start, limit) else {
        return Ok(None);
    };
    let Some(box_at) =
        handle_run_end(r, run).filter(|&end| end.checked_sub(4).is_some_and(|at| r.ffs(at, 4)))
    else {
        return Ok(None);
    };
    let Some(flag_at) = box_at.checked_add(BOX_TO_FLAG) else {
        return Ok(None);
    };
    let Some(end) = frame_end(r, flag_at) else {
        return Ok(None);
    };
    let Some(next) = next_object_within(r, end, NAMED_REACH)? else {
        return Ok(None);
    };
    Ok((next_named_object(r, next, 1)? == Some(next)).then_some(next))
}
