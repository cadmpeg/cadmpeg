// SPDX-License-Identifier: Apache-2.0
//! Kernel carrier projection through the shared Parasolid readers.

use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_parasolid::geometry::nurbs::{self, BCurve};
use cadmpeg_parasolid::geometry::Analytic;
use cadmpeg_parasolid::records::node_type as kind;
use cadmpeg_parasolid::records::primary::Node;

use crate::carrier::{analytic, referenced, Nodes};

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

#[cfg(test)]
mod tests {
    use super::{runs_against_carrier, trim_basis};
    use crate::carrier::Nodes;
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
        let bytes = crate::test_support::carrier_partition(builder.stream_body());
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
