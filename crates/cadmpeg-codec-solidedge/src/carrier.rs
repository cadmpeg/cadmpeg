// SPDX-License-Identifier: Apache-2.0
//! The primary nodes of a partition by index, and the analytic and NURBS
//! surfaces that they carry.

use std::collections::BTreeMap;

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_parasolid::geometry::nurbs;
use cadmpeg_parasolid::geometry::Analytic;
use cadmpeg_parasolid::records::primary::Node;

pub(crate) type Nodes<'a> = BTreeMap<u32, Node<'a>>;

pub(crate) use cadmpeg_parasolid::geometry::analytic_of as analytic;

pub(crate) fn referenced<'a>(nodes: &Nodes<'a>, node: Node<'_>, field: &str) -> Option<Node<'a>> {
    nodes.get(&node.pointer(field)?).copied()
}

pub(crate) fn surface(nodes: &Nodes<'_>, node: Node<'_>) -> Option<SurfaceGeometry> {
    if let Some(Analytic::Surface(geometry)) = analytic(node) {
        return Some(geometry);
    }
    nurbs::b_surface_of(nodes, node, false)
        .map(|surface| SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)))
}
