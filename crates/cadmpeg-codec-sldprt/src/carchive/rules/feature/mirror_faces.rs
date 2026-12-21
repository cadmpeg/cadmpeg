//! The face list a body mirror (`moMirrorSolid_c`) can write after its mark record.

use super::super::super::reader::{bad, Ptr, Reader, Res};
use super::isclass;

/// The zero bytes before the face count.
const FACE_LIST_LEAD: usize = 40;
/// The zero bytes after the faces, before the body block.
const FACE_LIST_TAIL: usize = 18;
/// The most faces in the list.
const FACE_LIST_LIMIT: u32 = 64;

/// The face count of a face list at the reader's position: 40 zero bytes, a little-endian u32
/// count and a `moCompFace_c`.
fn face_count_at(r: &Reader<'_>) -> Option<u32> {
    r.zeros(r.p, FACE_LIST_LEAD)
        .then(|| r.pu32(r.p + FACE_LIST_LEAD).ok())
        .flatten()
        .filter(|n| (1..=FACE_LIST_LIMIT).contains(n))
        .filter(|_| isclass(r, r.p + FACE_LIST_LEAD + 4, &["moCompFace_c"]).unwrap_or(false))
}

/// Whether eighteen zero bytes and `block` stand at the reader's position.
fn face_list_tail_at(r: &Reader<'_>, block: &[u8]) -> bool {
    r.zeros(r.p, FACE_LIST_TAIL) && r.eq(r.p + FACE_LIST_TAIL, block)
}

/// Reads the face list, when one stands at the reader's position: 40 zero bytes, a count, that
/// many `moCompFace_c` objects and eighteen zero bytes before the body block, which opens with
/// `block`.
pub(super) fn face_list(r: &mut Reader<'_>, block: &[u8]) -> Res<Option<Vec<Ptr>>> {
    let Some(count) = face_count_at(r) else {
        return Ok(None);
    };
    r.skip(FACE_LIST_LEAD + 4);
    let faces = (0..count)
        .map(|_| r.ptr(Some(&["moCompFace_c"])))
        .collect::<Res<Vec<_>>>()?;
    if !face_list_tail_at(r, block) {
        return Err(bad(format!("mirror face list tail at +{}", r.p)));
    }
    r.skip(FACE_LIST_TAIL);
    Ok(Some(faces))
}

#[cfg(test)]
mod tests;
