//! The material folder that a cut-list folder can write before its body list.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::super::reader::{bad, Ptr, Reader, Res};
use super::{isclass, SUOBLIST};

const MATERIAL_LIST_GAP: usize = 8;

/// Reads the `moMaterialFolder_c` that a cut-list folder can write after up to `zeros` zero bytes,
/// and the zero bytes after it, up to the body list (`suObList`). Reads nothing when no material
/// folder stands there.
pub(super) fn material_before_bodies(r: &mut Reader<'_>, zeros: usize) -> Res<Option<Ptr>> {
    let Some(run) = (0..=zeros).find(|&run| {
        r.zeros(r.p, run)
            && r.p
                .checked_add(run)
                .is_some_and(|at| isclass(r, at, &["moMaterialFolder_c"]).unwrap_or(false))
    }) else {
        return Ok(None);
    };
    r.skip(run);
    let folder = r.ptr(Some(&["moMaterialFolder_c"]))?;
    let Some(gap) = (0..=MATERIAL_LIST_GAP).step_by(2).find(|&gap| {
        r.zeros(r.p, gap)
            && r.p
                .checked_add(gap)
                .is_some_and(|at| isclass(r, at, SUOBLIST).unwrap_or(false))
    }) else {
        return Err(bad(format!(
            "cut list material folder: no body list at +{}",
            r.p
        )));
    };
    r.skip(gap);
    Ok(Some(folder))
}
