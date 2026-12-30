// SPDX-License-Identifier: Apache-2.0
//! The primary nodes of a partition by index, and the analytic and NURBS
//! surfaces that they carry.

use std::collections::BTreeMap;

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_parasolid::geometry::nurbs::{self, Knots, SurfaceFields};
use cadmpeg_parasolid::geometry::{self, Analytic};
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
    if node.kind() != kind::B_SURFACE {
        return None;
    }
    let data = referenced(nodes, node, "nurbs")?;
    let vertices = referenced(nodes, data, "bspline_vertices")?.reals("vertices")?;
    let u_mult = referenced(nodes, data, "u_knot_mult")?.shorts("mult")?;
    let v_mult = referenced(nodes, data, "v_knot_mult")?.shorts("mult")?;
    let u_knots = referenced(nodes, data, "u_knots")?.reals("knots")?;
    let v_knots = referenced(nodes, data, "v_knots")?.reals("knots")?;
    let fields = SurfaceFields {
        degrees: [
            u32::from(data.short("u_degree")?),
            u32::from(data.short("v_degree")?),
        ],
        vertex_counts: [
            usize::try_from(data.integer("n_u_vertices")?).ok()?,
            usize::try_from(data.integer("n_v_vertices")?).ok()?,
        ],
        vertex_dim: usize::from(data.short("vertex_dim")?),
        rational: data.logical("rational")?,
        periodic: [data.logical("u_periodic")?, data.logical("v_periodic")?],
        vertices: &vertices,
        knots: [
            Knots {
                count: usize::try_from(data.integer("n_u_knots")?).ok()?,
                multiplicities: &u_mult,
                values: &u_knots,
            },
            Knots {
                count: usize::try_from(data.integer("n_v_knots")?).ok()?,
                multiplicities: &v_mult,
                values: &v_knots,
            },
        ],
    };
    nurbs::b_surface(&fields, false)
        .ok()
        .map(|surface| SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)))
}
