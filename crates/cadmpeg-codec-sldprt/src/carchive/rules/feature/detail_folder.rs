//! The author record of a detail folder (`moDetailFolder_c`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::super::reader::{Reader, Res, V};
use super::{block, objat};
use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;

/// The bytes after a detail folder's block before its author record, zero but for an f64 `1`.
const AUTHOR_LEAD: usize = 104;
/// The most nonzero bytes among those bytes: the f64 `1`.
const AUTHOR_LEAD_SET: usize = 8;
const AUTHOR_WORD: usize = 4;

const AUTHOR_OWNER: &str = "moInkMarkupView_c";

/// The author record that can follow the block of a detail folder outside an [`AUTHOR_OWNER`]:
/// [`AUTHOR_LEAD`] bytes, a little-endian u32 (the folder's identifier), the author as a Unicode
/// `CString`, a u32 time stamp, a further feature-object block and the folder's u32 `0`. Returns
/// the author and that block's children.
pub(super) fn author_record(r: &mut Reader<'_>, class: &str) -> Res<Option<(V, V)>> {
    if r.open
        .iter()
        .rev()
        .nth(1)
        .is_some_and(|(parent, _)| &**parent == AUTHOR_OWNER)
    {
        return Ok(None);
    }
    let lead_set = r
        .slice(r.p, AUTHOR_LEAD)
        .iter()
        .filter(|&&byte| byte != 0)
        .count();
    let Some(marker_at) =
        r.p.checked_add(AUTHOR_LEAD)
            .and_then(|at| at.checked_add(AUTHOR_WORD))
    else {
        return Ok(None);
    };
    if lead_set > AUTHOR_LEAD_SET || !r.eq(marker_at, &STRING_MARKER) {
        return Ok(None);
    }
    r.skip(AUTHOR_LEAD);
    r.u32()?;
    let author = r.cstring()?;
    r.u32()?;
    let kids = block(r, class, false)?;
    if !objat(r, r.p)
        && r.zeros(r.p, AUTHOR_WORD)
        && r.p.checked_add(AUTHOR_WORD).is_some_and(|at| objat(r, at))
    {
        // The folder's u32 `0` after the block.
        r.skip(AUTHOR_WORD);
    }
    Ok(Some((V::Str(author), kids)))
}
