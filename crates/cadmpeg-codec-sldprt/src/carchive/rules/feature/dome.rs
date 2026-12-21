// SPDX-License-Identifier: Apache-2.0
//! Features framed by a mark record after a fixed lead (`moDome_c`, `moPPGordonFeature_c`,
//! `moRib_c`).

use super::{feature, framed_tail_from, isclass, FRAME_REACH, GORDON_FRAME_REACH, PMARK};
use crate::carchive::reader::{bad, Reader, Res, V};

/// The bytes between a dome's or Gordon surface's feature block and its
/// mark record.
const DOME_LEAD: usize = 58;

/// `moDome_c`, `moPPGordonFeature_c`: a feature, 58 bytes, a mark record
/// and a block that ends at the next named object.
pub(crate) fn dome(r: &mut Reader<'_>, class: &str) -> Res<V> {
    let mut n = feature(r, class)?;
    let lead = r.slice(r.p, DOME_LEAD).to_vec();
    if !isclass(r, r.p + DOME_LEAD, PMARK)? {
        return Err(bad(format!(
            "{class}: no mark record at +{}",
            r.p + DOME_LEAD
        )));
    }
    r.skip(DOME_LEAD);
    let mark = r.ptr(Some(PMARK))?;
    let mut parts = Vec::new();
    let (before_frame, reach): (&[&str], usize) = if class == "moPPGordonFeature_c" {
        (&["moCompFace_c"], GORDON_FRAME_REACH)
    } else if class == "moDome_c" {
        // The dome's faces.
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
    n.set("lead", V::Bytes(lead));
    n.set("mark", V::from(mark));
    n.set("parts", V::from(parts));
    Ok(n)
}
