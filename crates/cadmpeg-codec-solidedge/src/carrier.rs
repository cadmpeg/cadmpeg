// SPDX-License-Identifier: Apache-2.0
//! The primary nodes of a partition by index, and the analytic and NURBS
//! surfaces that they carry.

use std::collections::BTreeMap;

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_parasolid::geometry::nurbs;
use cadmpeg_parasolid::geometry::{self, Analytic};
use cadmpeg_parasolid::records::node_type as kind;
use cadmpeg_parasolid::records::primary::Node;

pub(crate) type Nodes<'a> = BTreeMap<u32, Node<'a>>;

pub(crate) fn analytic(node: Node<'_>) -> Option<Analytic> {
    let mut values = Vec::new();
    let vectors: &[&str] = match node.kind() {
        kind::LINE => &["pvec", "direction"],
        kind::PLANE => &["pvec", "normal", "x_axis"],
        kind::CIRCLE | kind::ELLIPSE => &["centre", "normal", "x_axis"],
        kind::CYLINDER | kind::CONE => &["pvec", "axis"],
        kind::SPHERE => &["centre"],
        kind::TORUS => &["centre", "axis"],
        _ => return None,
    };
    for name in vectors {
        values.extend(node.vector(name)?);
    }
    match node.kind() {
        kind::CIRCLE => values.push(node.real("radius")?),
        kind::ELLIPSE => {
            values.push(node.real("major_radius")?);
            values.push(node.real("minor_radius")?);
        }
        kind::CYLINDER => {
            values.push(node.real("radius")?);
            values.extend(node.vector("x_axis")?);
        }
        kind::CONE => {
            values.push(node.real("radius")?);
            values.push(node.real("sin_half_angle")?);
            values.push(node.real("cos_half_angle")?);
            values.extend(node.vector("x_axis")?);
        }
        kind::SPHERE => {
            values.push(node.real("radius")?);
            values.extend(node.vector("axis")?);
            values.extend(node.vector("x_axis")?);
        }
        kind::TORUS => {
            values.push(node.real("major_radius")?);
            values.push(node.real("minor_radius")?);
            values.extend(node.vector("x_axis")?);
        }
        _ => {}
    }
    geometry::analytic(node.kind(), &values).ok()
}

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
