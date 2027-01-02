// SPDX-License-Identifier: Apache-2.0
//! The primary nodes of a partition by index, and the analytic and NURBS
//! surfaces that they carry.

use std::collections::BTreeMap;

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_parasolid::geometry::nurbs;
use cadmpeg_parasolid::geometry::{analytic_of, Analytic};
use cadmpeg_parasolid::records::node_type as kind;
use cadmpeg_parasolid::records::primary::Node;

pub(crate) type Nodes<'a> = BTreeMap<u32, Node<'a>>;

/// The node index that `field` names, unless the field states no node.
pub(crate) fn ptr(node: Node<'_>, field: &str) -> Option<u32> {
    node.pointer(field).filter(|index| *index > 1)
}

/// The key string of the attribute definition at `definition`.
pub(crate) fn definition_key(nodes: &Nodes<'_>, definition: u32) -> Option<Vec<u8>> {
    let definition = nodes
        .get(&definition)
        .filter(|node| node.kind() == kind::ATTRIB_DEF)?;
    let key = nodes
        .get(&ptr(*definition, "identifier")?)
        .filter(|node| node.kind() == kind::ATT_DEF_ID)?;
    key.chars("string")
}

pub(crate) fn referenced<'a>(nodes: &Nodes<'a>, node: Node<'_>, field: &str) -> Option<Node<'a>> {
    nodes.get(&node.pointer(field)?).copied()
}

pub(crate) fn surface(nodes: &Nodes<'_>, node: Node<'_>) -> Option<SurfaceGeometry> {
    if let Some(Analytic::Surface(geometry)) = analytic_of(node) {
        return Some(geometry);
    }
    nurbs::b_surface_of(nodes, node, false)
        .map(|surface| SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)))
}
