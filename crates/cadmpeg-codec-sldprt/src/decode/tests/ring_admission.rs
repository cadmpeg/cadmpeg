// SPDX-License-Identifier: Apache-2.0
//! Decode tests of a vertexless ring EDGE on a bounded circle or ellipse.

use std::io::Cursor;

use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::SldprtLossCode;
use crate::test_support::container::{make_block, outer_header};
use crate::test_support::parasolid::sequence::loopless_nodes;
use crate::test_support::parasolid::sequence::node_fields;
use crate::SldprtCodec;
use cadmpeg_parasolid::test_support::sequence::{sequence_of, F};

fn decode(nodes: &[(u16, u16, Vec<F>)]) -> Topology {
    decode_with_losses(nodes).0
}

fn decode_with_losses(nodes: &[(u16, u16, Vec<F>)]) -> (Topology, Vec<LossNote>) {
    let (payload, _) = sequence_of(nodes);
    let mut file = outer_header();
    file.extend_from_slice(&make_block(0x20, "Contents/Config-0-Partition", &payload));
    let options = DecodeOptions {
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(file), &options)
        .unwrap();
    (
        decoded.ir().geometry.clone(),
        decoded.report().losses.clone(),
    )
}

fn ellipse_sheet(partner: bool) -> Vec<(u16, u16, Vec<F>)> {
    use F::{C, I, P, R, V};
    let mut nodes = loopless_nodes(50);
    nodes[0].2[14] = F::B(3);
    nodes[3].2[5] = P(6);
    #[rustfmt::skip]
    nodes.extend([
        (15, 6, vec![I(5), P(1), P(7), P(5), P(1)]),
        (17, 7, vec![P(1), P(6), P(7), P(7), P(1), P(if partner {11} else {1}), P(8), P(1), P(1), C(b'+')]),
        (17, 11, vec![P(1), P(1), P(1), P(1), P(1), P(7), P(8), P(1), P(1), C(b'-')]),
        (16, 8, vec![I(6), P(1), R(cadmpeg_parasolid::test_support::sequence::NULL_REAL), P(7), P(1), P(1), P(21), P(1), P(1), P(2)]),
        (32, 21, vec![I(7), P(1), P(1), P(1), P(1), P(1), C(b'+'), V([0.0; 3]), V([0.0, 0.0, 1.0]), V([1.0, 0.0, 0.0]), R(0.007), R(0.002)]),
    ]);
    nodes
}

fn bound_ellipse(nodes: &mut Vec<(u16, u16, Vec<F>)>, [low, high]: [f64; 2]) {
    use F::{C, I, P, R, V};
    nodes.iter_mut().find(|(kind, _, _)| *kind == 32).unwrap().1 = 22;
    let point = |t: f64| [0.007 * t.cos(), 0.002 * t.sin(), 0.0];
    #[rustfmt::skip]
    nodes.push((133, 21, vec![I(8), P(1), P(1), P(1), P(1), P(1), C(b'+'), P(22), V(point(low)), V(point(high)), R(low), R(high)]));
}

#[test]
fn decreasing_full_ring_bounds_keep_the_face_boundary() {
    for (range, circle) in [
        ([std::f64::consts::TAU, 0.0], true),
        ([3.0 * std::f64::consts::PI, std::f64::consts::PI], false),
    ] {
        let mut nodes = ellipse_sheet(true);
        bound_ellipse(&mut nodes, range);
        if circle {
            let basis = nodes.iter_mut().find(|(kind, _, _)| *kind == 32).unwrap();
            basis.0 = 31;
            basis.2.pop();
        }
        let out = decode(&nodes);
        assert_eq!(
            (out.faces.len(), out.edges.len(), out.vertices.len()),
            (1, 1, 1)
        );
        assert!(!out.faces[0].loops.is_partial());
        assert_eq!(
            out.edges[0].param_range().unwrap().get(),
            [range[1], range[0]]
        );
        let ends = out.edges[0].ends.as_ref().unwrap();
        assert_eq!(ends.start, ends.end);
    }
}

#[test]
fn full_ring_bounds_with_rounded_ends_keep_the_face_boundary() {
    use std::f64::consts::{PI, TAU};
    let range = [PI - 4.0 * f64::EPSILON, 3.0 * PI - 4.0 * f64::EPSILON];
    assert_ne!(range[1] - range[0], TAU);
    for range in [range, [range[1], range[0]]] {
        let mut nodes = ellipse_sheet(true);
        bound_ellipse(&mut nodes, range);
        let out = decode(&nodes);
        assert_eq!(
            (out.faces.len(), out.edges.len(), out.vertices.len()),
            (1, 1, 1)
        );
        assert!(!out.faces[0].loops.is_partial());
        let ends = out.edges[0].ends.as_ref().unwrap();
        assert_eq!(ends.start, ends.end);
    }
}

#[test]
fn decreasing_bounds_require_a_full_traversal_and_reciprocal_fins() {
    for (range, partner, same_sense) in [
        ([std::f64::consts::PI, 0.0], true, false),
        ([2.0 * std::f64::consts::TAU, 0.0], true, false),
        ([std::f64::consts::TAU, 0.0], false, false),
        ([std::f64::consts::TAU, 0.0], true, true),
    ] {
        let mut nodes = ellipse_sheet(partner);
        bound_ellipse(&mut nodes, range);
        if same_sense {
            node_fields(&mut nodes, 17, 11)[9] = F::C(b'+');
        }
        let out = decode(&nodes);
        assert!(out.edges.is_empty());
        assert!(out.faces[0].loops.is_partial());
    }
}

#[test]
fn a_ring_whose_trim_states_another_point_starts_on_its_curve() {
    let conflict = SldprtLossCode::TopologyRingEdgeStartConflict.kind();
    for (moved, charged) in [(0.0, false), (0.001, true)] {
        let mut nodes = ellipse_sheet(true);
        bound_ellipse(&mut nodes, [0.0, std::f64::consts::TAU]);
        let trim = node_fields(&mut nodes, 133, 21);
        for point in &mut trim[8..10] {
            *point = F::V([0.007, moved, 0.0]);
        }
        let (out, losses) = decode_with_losses(&nodes);
        assert_eq!(out.points.len(), 1);
        let start = out.points[0].position().get();
        assert!(start.distance([7.0, 0.0, 0.0].into()) < 1.0e-9, "{start:?}");
        assert_eq!(losses.iter().any(|loss| loss.code == conflict), charged);
    }
}
