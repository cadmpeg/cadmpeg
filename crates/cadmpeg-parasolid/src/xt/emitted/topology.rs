// SPDX-License-Identifier: Apache-2.0
//! Compact topology records of the emitted XT stream form.
//!
//! The emitter writes six compact topology families at stream scope: FACE
//! (`00 0e`), LOOP (`00 0f`), EDGE (`00 10`), FIN (`00 11`), VERTEX
//! (`00 12`), and POINT (`00 1d`) (`parasolid.md` §5.1). Every record
//! opens with `00 TT`, an optional `0xff`, then a native pointer identity and,
//! for most families, an ordinal. The partition framing writes adjacent cells;
//! the Deltas framing writes `[hi][lo][01]` triples. The magic
//! `c2 bc 92 8f 99 6e 00 00` anchors the FACE and EDGE framings.
//!
//! The scan admits a record only when exactly one candidate reading passes
//! every structural invariant. `Tables` keeps the admitted identities, the
//! retained frame bytes, and the ambiguity marks. `table_spans` reports the
//! exact body-relative extent of each admitted record for the exact-read
//! ledger. The payload-exclusion windows stay with the host: they name carrier
//! and attribute extents the host families own.

use crate::layout;
use cadmpeg_core::decode::View;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RecordLayout {
    pub(crate) len: usize,
    pub(crate) attributes_head: usize,
    pub(crate) tolerance: usize,
    pub(crate) refs: usize,
    pub(crate) sense: usize,
    pub(crate) surface_front_refs: usize,
    pub(crate) node_id: usize,
    pub(crate) owner: usize,
    pub(crate) xyz: usize,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct CompactLayout {
    pub(crate) face_bare: RecordLayout,
    pub(crate) face_tripled: RecordLayout,
    pub(crate) edge_bare: RecordLayout,
    pub(crate) edge_tripled: RecordLayout,
    pub(crate) loop_bare: RecordLayout,
    pub(crate) loop_tripled: RecordLayout,
    pub(crate) fin_bare: RecordLayout,
    pub(crate) fin_tripled: RecordLayout,
    pub(crate) vertex_bare: RecordLayout,
    pub(crate) vertex_tripled: RecordLayout,
    pub(crate) point_bare: RecordLayout,
    pub(crate) point_tripled: RecordLayout,
}

/// The record layouts of the primary and Deltas framings of `parasolid.md` §5.1.
pub(crate) const LAYOUT: CompactLayout = CompactLayout {
    face_bare: RecordLayout {
        len: layout::face_bare::LEN,
        attributes_head: layout::face_bare::ATTRIBUTES_HEAD,
        tolerance: layout::face_bare::TOLERANCE,
        refs: layout::face_bare::REFS,
        sense: layout::face_bare::SENSE,
        surface_front_refs: layout::face_bare::SURFACE_FRONT_REFS,
        node_id: layout::face_bare::NODE_ID,
        owner: 0,
        xyz: 0,
    },
    face_tripled: RecordLayout {
        len: layout::face_tripled::LEN,
        attributes_head: layout::face_tripled::ATTRIBUTES_HEAD,
        tolerance: layout::face_tripled::TOLERANCE,
        refs: layout::face_tripled::REFS,
        sense: layout::face_tripled::SENSE,
        surface_front_refs: layout::face_tripled::SURFACE_FRONT_REFS,
        node_id: layout::face_tripled::NODE_ID,
        owner: 0,
        xyz: 0,
    },
    edge_bare: RecordLayout {
        len: layout::edge_bare::LEN,
        attributes_head: layout::edge_bare::ATTRIBUTES_HEAD,
        tolerance: layout::edge_bare::TOLERANCE,
        refs: layout::edge_bare::REFS,
        sense: 0,
        surface_front_refs: 0,
        node_id: layout::edge_bare::NODE_ID,
        owner: 0,
        xyz: 0,
    },
    edge_tripled: RecordLayout {
        len: layout::edge_tripled::LEN,
        attributes_head: layout::edge_tripled::ATTRIBUTES_HEAD,
        tolerance: layout::edge_tripled::TOLERANCE,
        refs: layout::edge_tripled::REFS,
        sense: 0,
        surface_front_refs: 0,
        node_id: layout::edge_tripled::NODE_ID,
        owner: 0,
        xyz: 0,
    },
    loop_bare: RecordLayout {
        len: layout::loop_bare::LEN,
        attributes_head: 0,
        tolerance: 0,
        refs: layout::loop_bare::REFS,
        sense: 0,
        surface_front_refs: 0,
        node_id: layout::loop_bare::NODE_ID,
        owner: 0,
        xyz: 0,
    },
    loop_tripled: RecordLayout {
        len: layout::loop_tripled::LEN,
        attributes_head: 0,
        tolerance: 0,
        refs: layout::loop_tripled::REFS,
        sense: 0,
        surface_front_refs: 0,
        node_id: layout::loop_tripled::NODE_ID,
        owner: 0,
        xyz: 0,
    },
    fin_bare: RecordLayout {
        len: layout::fin_bare::LEN,
        attributes_head: 0,
        tolerance: 0,
        refs: layout::fin_bare::REFS,
        sense: layout::fin_bare::SENSE,
        surface_front_refs: 0,
        node_id: 0,
        owner: 0,
        xyz: 0,
    },
    fin_tripled: RecordLayout {
        len: layout::fin_tripled::LEN,
        attributes_head: 0,
        tolerance: 0,
        refs: layout::fin_tripled::REFS,
        sense: layout::fin_tripled::SENSE,
        surface_front_refs: 0,
        node_id: 0,
        owner: 0,
        xyz: 0,
    },
    vertex_bare: RecordLayout {
        len: layout::vertex_bare::LEN,
        attributes_head: 0,
        tolerance: layout::vertex_bare::TOLERANCE,
        refs: layout::vertex_bare::REFS,
        sense: 0,
        surface_front_refs: 0,
        node_id: layout::vertex_bare::NODE_ID,
        owner: layout::vertex_bare::OWNER,
        xyz: 0,
    },
    vertex_tripled: RecordLayout {
        len: layout::vertex_tripled::LEN,
        attributes_head: 0,
        tolerance: layout::vertex_tripled::TOLERANCE,
        refs: layout::vertex_tripled::REFS,
        sense: 0,
        surface_front_refs: 0,
        node_id: layout::vertex_tripled::NODE_ID,
        owner: layout::vertex_tripled::OWNER,
        xyz: 0,
    },
    point_bare: RecordLayout {
        len: layout::point_bare::LEN,
        attributes_head: 0,
        tolerance: 0,
        refs: layout::point_bare::REFS,
        sense: 0,
        surface_front_refs: 0,
        node_id: layout::point_bare::NODE_ID,
        owner: 0,
        xyz: layout::point_bare::XYZ,
    },
    point_tripled: RecordLayout {
        len: layout::point_tripled::LEN,
        attributes_head: 0,
        tolerance: 0,
        refs: layout::point_tripled::REFS,
        sense: 0,
        surface_front_refs: 0,
        node_id: layout::point_tripled::NODE_ID,
        owner: 0,
        xyz: layout::point_tripled::XYZ,
    },
};

pub(crate) fn record_starts(bytes: &[u8], offset: usize, tag: u8) -> impl Iterator<Item = usize> {
    let at = offset
        .checked_add(2)
        .filter(|end| bytes.get(offset..*end) == Some(&[0, tag]));
    let prefixed = at
        .filter(|at| bytes.get(*at) == Some(&0xff))
        .and_then(|at| at.checked_add(1));
    [prefixed, at].into_iter().flatten()
}

/// Read one big-endian u16 as a native word.
pub(crate) fn word_at(bytes: &[u8], at: usize) -> Option<u32> {
    View::u16_be_at(bytes, at).map(u32::from)
}

mod face_body {
    use super::LAYOUT;
    pub(crate) const LEN: usize = LAYOUT.face_bare.len;
    pub(crate) const NODE_ID: usize = LAYOUT.face_bare.node_id;
    pub(crate) const ATTRIBUTES_HEAD: usize = LAYOUT.face_bare.attributes_head;
    pub(crate) const TOLERANCE: usize = LAYOUT.face_bare.tolerance;
    pub(crate) const REFS: usize = LAYOUT.face_bare.refs;
    pub(crate) const SENSE: usize = LAYOUT.face_bare.sense;
    pub(crate) const SURFACE_FRONT_REFS: usize = LAYOUT.face_bare.surface_front_refs;
}

mod face_delta {
    use super::LAYOUT;
    pub(crate) const LEN: usize = LAYOUT.face_tripled.len;
    pub(crate) const NODE_ID: usize = LAYOUT.face_tripled.node_id;
    pub(crate) const ATTRIBUTES_HEAD: usize = LAYOUT.face_tripled.attributes_head;
    pub(crate) const TOLERANCE: usize = LAYOUT.face_tripled.tolerance;
    pub(crate) const REFS: usize = LAYOUT.face_tripled.refs;
    pub(crate) const SENSE: usize = LAYOUT.face_tripled.sense;
    pub(crate) const SURFACE_FRONT_REFS: usize = LAYOUT.face_tripled.surface_front_refs;
}

mod edge_body {
    use super::LAYOUT;
    pub(crate) const LEN: usize = LAYOUT.edge_bare.len;
    pub(crate) const NODE_ID: usize = LAYOUT.edge_bare.node_id;
    pub(crate) const ATTRIBUTES_HEAD: usize = LAYOUT.edge_bare.attributes_head;
    pub(crate) const TOLERANCE: usize = LAYOUT.edge_bare.tolerance;
    pub(crate) const REFS: usize = LAYOUT.edge_bare.refs;
}

mod edge_delta {
    use super::LAYOUT;
    pub(crate) const LEN: usize = LAYOUT.edge_tripled.len;
    pub(crate) const NODE_ID: usize = LAYOUT.edge_tripled.node_id;
    pub(crate) const ATTRIBUTES_HEAD: usize = LAYOUT.edge_tripled.attributes_head;
    pub(crate) const TOLERANCE: usize = LAYOUT.edge_tripled.tolerance;
    pub(crate) const REFS: usize = LAYOUT.edge_tripled.refs;
}

mod loop_body {
    use super::LAYOUT;
    pub(crate) const LEN: usize = LAYOUT.loop_bare.len;
    pub(crate) const NODE_ID: usize = LAYOUT.loop_bare.node_id;
    pub(crate) const REFS: usize = LAYOUT.loop_bare.refs;
}

mod loop_delta {
    use super::LAYOUT;
    pub(crate) const LEN: usize = LAYOUT.loop_tripled.len;
    pub(crate) const NODE_ID: usize = LAYOUT.loop_tripled.node_id;
    pub(crate) const REFS: usize = LAYOUT.loop_tripled.refs;
}

mod fin_body {
    use super::LAYOUT;
    pub(crate) const LEN: usize = LAYOUT.fin_bare.len;
    pub(crate) const REFS: usize = LAYOUT.fin_bare.refs;
    pub(crate) const SENSE: usize = LAYOUT.fin_bare.sense;
}

mod fin_delta {
    use super::LAYOUT;
    pub(crate) const LEN: usize = LAYOUT.fin_tripled.len;
    pub(crate) const REFS: usize = LAYOUT.fin_tripled.refs;
    pub(crate) const SENSE: usize = LAYOUT.fin_tripled.sense;
}

mod vertex_body {
    use super::LAYOUT;
    pub(crate) const LEN: usize = LAYOUT.vertex_bare.len;
    pub(crate) const NODE_ID: usize = LAYOUT.vertex_bare.node_id;
    pub(crate) const REFS: usize = LAYOUT.vertex_bare.refs;
    pub(crate) const TOLERANCE: usize = LAYOUT.vertex_bare.tolerance;
    pub(crate) const OWNER: usize = LAYOUT.vertex_bare.owner;
}

mod vertex_delta {
    use super::LAYOUT;
    pub(crate) const LEN: usize = LAYOUT.vertex_tripled.len;
    pub(crate) const NODE_ID: usize = LAYOUT.vertex_tripled.node_id;
    pub(crate) const REFS: usize = LAYOUT.vertex_tripled.refs;
    pub(crate) const TOLERANCE: usize = LAYOUT.vertex_tripled.tolerance;
    pub(crate) const OWNER: usize = LAYOUT.vertex_tripled.owner;
}

mod world_pt {
    use super::LAYOUT;
    pub(crate) const LEN: usize = LAYOUT.point_bare.len;
    pub(crate) const NODE_ID: usize = LAYOUT.point_bare.node_id;
    pub(crate) const REFS: usize = LAYOUT.point_bare.refs;
    pub(crate) const XYZ: usize = LAYOUT.point_bare.xyz;
}

mod world_pt_delta {
    use super::LAYOUT;
    pub(crate) const LEN: usize = LAYOUT.point_tripled.len;
    pub(crate) const NODE_ID: usize = LAYOUT.point_tripled.node_id;
    pub(crate) const REFS: usize = LAYOUT.point_tripled.refs;
    pub(crate) const XYZ: usize = LAYOUT.point_tripled.xyz;
}

const _: () = {
    assert!(face_body::LEN == LAYOUT.face_bare.len);
    assert!(face_body::NODE_ID == LAYOUT.face_bare.node_id);
    assert!(face_body::ATTRIBUTES_HEAD == LAYOUT.face_bare.attributes_head);
    assert!(face_body::TOLERANCE == LAYOUT.face_bare.tolerance);
    assert!(face_body::REFS == LAYOUT.face_bare.refs);
    assert!(face_body::SENSE == LAYOUT.face_bare.sense);
    assert!(face_body::SURFACE_FRONT_REFS == LAYOUT.face_bare.surface_front_refs);
    assert!(face_delta::LEN == LAYOUT.face_tripled.len);
    assert!(face_delta::NODE_ID == LAYOUT.face_tripled.node_id);
    assert!(face_delta::ATTRIBUTES_HEAD == LAYOUT.face_tripled.attributes_head);
    assert!(face_delta::TOLERANCE == LAYOUT.face_tripled.tolerance);
    assert!(face_delta::REFS == LAYOUT.face_tripled.refs);
    assert!(face_delta::SENSE == LAYOUT.face_tripled.sense);
    assert!(face_delta::SURFACE_FRONT_REFS == LAYOUT.face_tripled.surface_front_refs);
    assert!(edge_body::LEN == LAYOUT.edge_bare.len);
    assert!(edge_body::NODE_ID == LAYOUT.edge_bare.node_id);
    assert!(edge_body::ATTRIBUTES_HEAD == LAYOUT.edge_bare.attributes_head);
    assert!(edge_body::TOLERANCE == LAYOUT.edge_bare.tolerance);
    assert!(edge_body::REFS == LAYOUT.edge_bare.refs);
    assert!(edge_delta::LEN == LAYOUT.edge_tripled.len);
    assert!(edge_delta::NODE_ID == LAYOUT.edge_tripled.node_id);
    assert!(edge_delta::ATTRIBUTES_HEAD == LAYOUT.edge_tripled.attributes_head);
    assert!(edge_delta::TOLERANCE == LAYOUT.edge_tripled.tolerance);
    assert!(edge_delta::REFS == LAYOUT.edge_tripled.refs);
    assert!(loop_body::LEN == LAYOUT.loop_bare.len);
    assert!(loop_body::NODE_ID == LAYOUT.loop_bare.node_id);
    assert!(loop_body::REFS == LAYOUT.loop_bare.refs);
    assert!(loop_delta::LEN == LAYOUT.loop_tripled.len);
    assert!(loop_delta::NODE_ID == LAYOUT.loop_tripled.node_id);
    assert!(loop_delta::REFS == LAYOUT.loop_tripled.refs);
    assert!(fin_body::LEN == LAYOUT.fin_bare.len);
    assert!(fin_body::REFS == LAYOUT.fin_bare.refs);
    assert!(fin_body::SENSE == LAYOUT.fin_bare.sense);
    assert!(fin_delta::LEN == LAYOUT.fin_tripled.len);
    assert!(fin_delta::REFS == LAYOUT.fin_tripled.refs);
    assert!(fin_delta::SENSE == LAYOUT.fin_tripled.sense);
    assert!(vertex_body::LEN == LAYOUT.vertex_bare.len);
    assert!(vertex_body::NODE_ID == LAYOUT.vertex_bare.node_id);
    assert!(vertex_body::REFS == LAYOUT.vertex_bare.refs);
    assert!(vertex_body::TOLERANCE == LAYOUT.vertex_bare.tolerance);
    assert!(vertex_body::OWNER == LAYOUT.vertex_bare.owner);
    assert!(vertex_delta::LEN == LAYOUT.vertex_tripled.len);
    assert!(vertex_delta::NODE_ID == LAYOUT.vertex_tripled.node_id);
    assert!(vertex_delta::REFS == LAYOUT.vertex_tripled.refs);
    assert!(vertex_delta::TOLERANCE == LAYOUT.vertex_tripled.tolerance);
    assert!(vertex_delta::OWNER == LAYOUT.vertex_tripled.owner);
    assert!(world_pt::LEN == LAYOUT.point_bare.len);
    assert!(world_pt::NODE_ID == LAYOUT.point_bare.node_id);
    assert!(world_pt::REFS == LAYOUT.point_bare.refs);
    assert!(world_pt::XYZ == LAYOUT.point_bare.xyz);
    assert!(world_pt_delta::LEN == LAYOUT.point_tripled.len);
    assert!(world_pt_delta::NODE_ID == LAYOUT.point_tripled.node_id);
    assert!(world_pt_delta::REFS == LAYOUT.point_tripled.refs);
    assert!(world_pt_delta::XYZ == LAYOUT.point_tripled.xyz);
};

/// Compact topology tables read from a schema node sequence.
pub mod nodes;

#[cfg(test)]
mod tests;
