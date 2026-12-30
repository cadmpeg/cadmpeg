//! The face list a body mirror (`moMirrorSolid_c`) can write after its mark record.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::super::reader::{bad, Ptr, Reader, Res};
use super::{isclass, PMARK_FACES};

const FACE_LIST_LEAD: usize = 40;
const FACE_LIST_HEAD: usize = FACE_LIST_LEAD + 4;
const FACE_LIST_TAIL: usize = 18;

/// The face count of a face list at the reader's position: 40 zero bytes, a little-endian u32
/// count and a `moCompFace_c`.
fn face_count_at(r: &Reader<'_>) -> Option<u32> {
    let count_at = r.p.checked_add(FACE_LIST_LEAD)?;
    let class_at = count_at.checked_add(4)?;
    r.zeros(r.p, FACE_LIST_LEAD)
        .then(|| r.pu32(count_at).ok())
        .flatten()
        .filter(|n| (1..=PMARK_FACES).contains(n))
        .filter(|_| isclass(r, class_at, &["moCompFace_c"]).unwrap_or(false))
}

fn face_list_tail_at(r: &Reader<'_>, block: &[u8]) -> bool {
    r.p.checked_add(FACE_LIST_TAIL)
        .is_some_and(|at| r.zeros(r.p, FACE_LIST_TAIL) && r.eq(at, block))
}

/// Reads the face list, when one stands at the reader's position: 40 zero bytes, a count, that
/// many `moCompFace_c` objects and eighteen zero bytes before the body block, which opens with
/// `block`.
pub(super) fn face_list(r: &mut Reader<'_>, block: &[u8]) -> Res<Option<Vec<Ptr>>> {
    let Some(count) = face_count_at(r) else {
        return Ok(None);
    };
    r.skip(FACE_LIST_HEAD);
    let faces = (0..count)
        .map(|_| r.ptr(Some(&["moCompFace_c"])))
        .collect::<Res<Vec<_>>>()?;
    if !face_list_tail_at(r, block) {
        return Err(bad(format!("mirror face list tail at +{}", r.p)));
    }
    r.skip(FACE_LIST_TAIL);
    Ok(Some(faces))
}
