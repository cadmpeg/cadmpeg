// SPDX-License-Identifier: Apache-2.0
//! The edges and the end of a surface extension.

use super::{bytes_to_next_object, ptrs, EXTEND_KEEPER_REACH};
use crate::carchive::reader::{Reader, Res, WalkedExtension, V};

/// Where the end type of a surface extension stands after its edges. The 64 zero bytes, the u16
/// count of the displayed distances and the u32 `0` before it are zero for an end at an entity.
const EXTEND_END: usize = 70;
/// The end types of an extension that runs up to a point and up to a surface.
const EXTEND_ENDS_AT_ENTITY: [u32; 2] = [1, 2];

/// `moExtendRefSurfaceData_c`: a little-endian u16 count and that many
/// edges (`moCompEdge_c`), then its bytes up to the next object.
pub(crate) fn extenddata(r: &mut Reader<'_>) -> Res<V> {
    let start = r.p;
    // The edges can name the faces of an earlier extension, so only the objects before them
    // show the faces of this one.
    let feature = r.open.iter().rev().nth(1).map_or(start, |(_, at)| *at);
    let mut own = r
        .trace
        .iter()
        .rev()
        .take_while(|object| object.at > feature);
    let own_faces = own.any(|object| &*object.class == "moExtensionSurfIdRep_c");
    let n = r.u16()?;
    let edges = ptrs(r, usize::from(n))?;
    let named = r.entities_from(start);
    let bytes = bytes_to_next_object(r, EXTEND_KEEPER_REACH, "extend data")?;
    let end = cadmpeg_core::decode::View::u32_le_at(&bytes, EXTEND_END);
    let up_to = bytes.starts_with(&[0; EXTEND_END])
        && end.is_some_and(|end| EXTEND_ENDS_AT_ENTITY.contains(&end));
    r.extensions.push(WalkedExtension {
        at: r.p,
        edges: named,
        up_to,
        own_faces,
    });
    Ok(V::map([
        ("edges", V::from(edges)),
        ("tail", V::Bytes(bytes)),
    ]))
}
