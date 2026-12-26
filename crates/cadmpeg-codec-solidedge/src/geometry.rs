// SPDX-License-Identifier: Apache-2.0
//! Kernel carrier projection through the shared Parasolid readers.

use std::collections::BTreeMap;

use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_parasolid::geometry::nurbs::{self, BCurve, Knots, SurfaceFields};
use cadmpeg_parasolid::geometry::{self, Analytic};
use cadmpeg_parasolid::records::node_type as kind;
use cadmpeg_parasolid::records::primary::Node;

pub(crate) type Nodes<'a> = BTreeMap<u32, Node<'a>>;

fn analytic(node: Node<'_>) -> Option<Analytic> {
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

fn referenced<'a>(nodes: &Nodes<'a>, node: Node<'_>, field: &str) -> Option<Node<'a>> {
    nodes.get(&node.pointer(field)?).copied()
}

pub(crate) fn trim_basis<'a>(nodes: &Nodes<'a>, node: Node<'a>) -> Node<'a> {
    let mut current = node;
    let mut seen = std::collections::BTreeSet::new();
    while current.kind() == kind::TRIMMED_CURVE && seen.insert(current.index()) {
        match referenced(nodes, current, "basis_curve") {
            Some(basis) => current = basis,
            None => break,
        }
    }
    current
}

pub(crate) fn runs_against_carrier(nodes: &Nodes<'_>, node: Node<'_>) -> bool {
    let mut current = node;
    let mut reversed = false;
    let mut seen = std::collections::BTreeSet::new();
    while seen.insert(current.index()) {
        reversed ^= current.char("sense") == Some(b'-');
        if current.kind() != kind::TRIMMED_CURVE {
            break;
        }
        let Some(basis) = referenced(nodes, current, "basis_curve") else {
            break;
        };
        current = basis;
    }
    reversed
}

pub(crate) fn curve(nodes: &Nodes<'_>, node: Node<'_>) -> Option<CurveGeometry> {
    if let Some(Analytic::Curve(curve)) = analytic(node) {
        return Some(curve);
    }
    if node.kind() == kind::INTERSECTION {
        return crate::intersection::curve(nodes, node).ok();
    }
    if node.kind() == kind::TRIMMED_CURVE {
        let basis = trim_basis(nodes, node);
        if basis.kind() != kind::TRIMMED_CURVE {
            return curve(nodes, basis);
        }
        return None;
    }
    match nurbs::b_curve_of(nodes, node)? {
        BCurve::Spatial(curve) => Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve))),
        BCurve::Planar(_) => None,
    }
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

#[cfg(test)]
mod tests {
    use super::{runs_against_carrier, trim_basis, Nodes};
    use cadmpeg_parasolid::records::{node_type as kind, PrimaryRecords};

    #[test]
    fn trimmed_curve_cycle_and_dangling_basis_stop_at_a_trimmed_curve() {
        let bytes = crate::test_support::trimmed_chart_partition();
        let records = PrimaryRecords::read(&bytes)
            .expect("header")
            .expect("partition");
        let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
        assert_eq!(trim_basis(&nodes, nodes[&10]).kind(), kind::TRIMMED_CURVE);
        assert_eq!(trim_basis(&nodes, nodes[&11]).kind(), kind::TRIMMED_CURVE);
    }

    #[test]
    fn each_negative_sense_of_a_trimmed_chain_reverses_the_direction_once() {
        for (negative, expected) in [
            (vec![], [false, false, false]),
            (vec![2], [true, true, true]),
            (vec![8], [false, true, true]),
            (vec![2, 8], [true, false, false]),
            (vec![2, 8, 9], [true, false, true]),
            (vec![10], [false, false, false]),
        ] {
            let mut bytes = crate::test_support::trimmed_chart_partition();
            let at: Vec<usize> = {
                let records = PrimaryRecords::read(&bytes)
                    .expect("header")
                    .expect("partition");
                records
                    .nodes()
                    .filter(|node| negative.contains(&node.index()))
                    .map(|node| node.field_range("sense").expect("sense field").start)
                    .collect()
            };
            assert_eq!(at.len(), negative.len());
            for at in at {
                bytes[at] = b'-';
            }
            let records = PrimaryRecords::read(&bytes)
                .expect("header")
                .expect("partition");
            let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
            assert_eq!(
                [2, 8, 9].map(|index| runs_against_carrier(&nodes, nodes[&index])),
                expected
            );
            assert_eq!(
                runs_against_carrier(&nodes, nodes[&10]),
                negative.contains(&10)
            );
        }
    }

    #[test]
    fn curve_follows_chained_trimmed_curves_to_basis() {
        use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
        let mut builder = XtNodes::new();
        builder
            .line(2, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0])
            .trimmed_curve(3, 2, [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]], [0.0, 1.0])
            .trimmed_curve(4, 3, [[0.0, 0.0, 0.0], [0.5, 0.0, 0.0]], [0.0, 0.5]);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"PS");
        for text in [
            b": TRANSMIT FILE (partition) node sequence".as_slice(),
            b"SCH_999_999_13006",
        ] {
            bytes.extend_from_slice(&u32::try_from(text.len()).unwrap().to_be_bytes());
            bytes.extend_from_slice(text);
        }
        bytes.extend(builder.stream_body());
        let records = PrimaryRecords::read(&bytes)
            .expect("header")
            .expect("partition");
        let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
        assert!(matches!(
            super::curve(&nodes, nodes[&4]),
            Some(super::CurveGeometry::Solved(
                super::SolvedCurveGeometry::Line(_)
            ))
        ));
    }
}
