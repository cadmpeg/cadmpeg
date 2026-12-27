// SPDX-License-Identifier: Apache-2.0
//! The rules that the native metadata of topology records keeps.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_asm::brep::records::WireMembers;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::index::records::TopologyRecords;

use super::F3dNative;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TopologyFault {
    /// The document holds no record that the metadata names.
    Target,
    /// An earlier metadata record of the same arena has the same target, or
    /// the same native index for a wire.
    Shared,
    /// Transform hints of a body that has no transform.
    Untransformed,
    /// Wire metadata whose edges or vertex its shell does not hold.
    WireMembers,
}

/// The identities of the metadata records of `native` that break each rule.
pub fn topology_faults(
    geometry: &Topology,
    native: &F3dNative,
) -> BTreeMap<TopologyFault, BTreeSet<String>> {
    fn targets<'a>(
        rows: impl Iterator<Item = (String, &'a str)>,
        held: impl Fn(&str) -> bool,
        fault: &mut impl FnMut(TopologyFault, String),
    ) {
        let mut seen = HashSet::new();
        for (id, target) in rows {
            if !held(target) {
                fault(TopologyFault::Target, id);
            } else if !seen.insert(target) {
                fault(TopologyFault::Shared, id);
            }
        }
    }
    macro_rules! rows {
        ($arena:ident, $target:ident) => {
            (native.$arena.iter()).map(|row| (row.id(), row.$target.as_str()))
        };
    }

    let records = TopologyRecords::new(geometry);
    let body = |id: &str| records.bodies(id).is_some();
    let edge = |id: &str| records.edges(id).is_some();
    let vertex = |id: &str| records.vertices(id).is_some();
    let face = |id: &str| records.faces(id).is_some();
    let mut faults = BTreeMap::<TopologyFault, BTreeSet<String>>::new();
    let mut fault = |fault: TopologyFault, id: String| {
        faults.entry(fault).or_default().insert(id);
    };
    targets(rows!(body_native_keys, body), body, &mut fault);
    targets(rows!(transform_hints, body), body, &mut fault);
    targets(rows!(edge_continuities, edge), edge, &mut fault);
    targets(rows!(edge_ownerships, edge), edge, &mut fault);
    targets(rows!(vertex_ownerships, vertex), vertex, &mut fault);
    targets(rows!(face_sidedness, face), face, &mut fault);
    for hints in &native.transform_hints {
        if (records.bodies(hints.body.as_str())).is_some_and(|body| body.transform.is_none()) {
            fault(TopologyFault::Untransformed, hints.id());
        }
    }
    let mut indices = HashSet::new();
    for wire in &native.wire_topologies {
        let Some(shell) = records.shells(wire.shell.as_str()) else {
            fault(TopologyFault::Target, wire.id());
            continue;
        };
        if !indices.insert(wire.record_index) {
            fault(TopologyFault::Shared, wire.id());
        }
        let held = match &wire.members {
            WireMembers::Edges(edges) => {
                let members = shell.wire_edges().collect::<HashSet<_>>();
                !edges.is_empty() && edges.iter().all(|edge| members.contains(edge))
            }
            WireMembers::Vertex(vertex) => shell.free_vertices().any(|member| member == vertex),
        };
        if !held {
            fault(TopologyFault::WireMembers, wire.id());
        }
    }
    faults
}
