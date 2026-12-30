// SPDX-License-Identifier: Apache-2.0
//! Features framed by a mark record after a fixed lead (`moDome_c`, `moPPGordonFeature_c`,
//! `moRib_c`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{feature, framed_tail_from, isclass, FRAME_REACH, GORDON_FRAME_REACH, PMARK};
use crate::carchive::reader::{bad, Reader, Res, V};

const DOME_LEAD: usize = 58;

/// The bytes before the last u32 of a dome that hold its options.
const DOME_OPTIONS: usize = 16;

/// Where the options of a dome start whose bytes after the mark record are `start..end`. A shorter
/// block holds none.
fn options_at(start: usize, end: usize) -> Option<usize> {
    let at = end
        .checked_sub(size_of::<u32>())?
        .checked_sub(DOME_OPTIONS)?;
    (at >= start).then_some(at)
}

/// `moDome_c`, `moPPGordonFeature_c`: a feature, 58 bytes, a mark record
/// and a block that ends at the next named object.
pub(crate) fn dome(r: &mut Reader<'_>, class: &str) -> Res<V> {
    let mut n = feature(r, class)?;
    let lead = r.slice(r.p, DOME_LEAD).to_vec();
    let mark_at =
        r.p.checked_add(DOME_LEAD)
            .ok_or_else(|| bad(format!("{class}: no mark record at +{}", r.p)))?;
    if !isclass(r, mark_at, PMARK)? {
        return Err(bad(format!("{class}: no mark record at +{mark_at}")));
    }
    r.skip(DOME_LEAD);
    let mark = r.ptr(Some(PMARK))?;
    let parts_start = r.p;
    let mut parts = Vec::new();
    let (before_frame, reach): (&[&str], usize) = if class == "moPPGordonFeature_c" {
        (&["moCompFace_c"], GORDON_FRAME_REACH)
    } else if class == "moDome_c" {
        (&["suObList"], FRAME_REACH)
    } else {
        (&[], FRAME_REACH)
    };
    framed_tail_from(
        r,
        &mut parts,
        &format!("{class}: no next object"),
        before_frame,
        reach,
    )?;
    let feature = n.get("oid").as_int();
    let options = options_at(parts_start, r.p);
    if class == "moDome_c" && options.is_some_and(|at| r.zeros(at, DOME_OPTIONS)) {
        r.plain_domes
            .extend(feature.and_then(|feature| u32::try_from(feature).ok()));
    }
    n.set("lead", V::Bytes(lead));
    n.set("mark", V::from(mark));
    n.set("parts", V::from(parts));
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::options_at;

    /// The zero bytes that end the mark record are no options of the dome.
    #[test]
    fn a_block_shorter_than_the_options_holds_none() {
        assert_eq!(options_at(100, 120), Some(100));
        assert_eq!(options_at(100, 119), None);
        assert_eq!(options_at(0, 19), None);
    }
}
