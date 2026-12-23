// SPDX-License-Identifier: Apache-2.0

use crate::decode::analytic::carriers::{ordered_face_loops, ordered_planar_face_loops};
use crate::decode::analytic::equations::PlaneEquation;
use crate::topology::HalfEdgeId;
use std::collections::BTreeMap;

/// A four-edge ring of face `face_id` over the curves from `first_curve`.
fn square_loop(face_id: u32, first_curve: u32) -> crate::topology::Loop {
    crate::test_support::closed_loop(
        std::num::NonZeroU32::new(face_id),
        (0_u32..4)
            .map(|index| HalfEdgeId {
                curve_id: first_curve + index,
                side: crate::topology::Side::Zero,
            })
            .collect(),
    )
}

/// The vertices of curves 1 to 8, which close two four-edge rings.
fn square_incidences() -> Vec<crate::topology::HalfEdgeVertexIncidence> {
    (1..=8)
        .map(|vertex| crate::topology::HalfEdgeVertexIncidence {
            half_edge: HalfEdgeId {
                curve_id: vertex,
                side: crate::topology::Side::Zero,
            },
            start_vertex_id: std::num::NonZeroU32::new(vertex).expect("one-based vertex fixture"),
            end_vertex_id: std::num::NonZeroU32::new(if vertex % 4 == 0 {
                vertex - 3
            } else {
                vertex + 1
            }),
        })
        .collect()
}

/// A square of half side 2 around a square of half side 1, both at `height`.
fn nested_square_points(height: f64) -> BTreeMap<u32, [f64; 3]> {
    BTreeMap::from([
        (1, [-2.0, -2.0, height]),
        (2, [2.0, -2.0, height]),
        (3, [2.0, 2.0, height]),
        (4, [-2.0, 2.0, height]),
        (5, [-1.0, -1.0, height]),
        (6, [1.0, -1.0, height]),
        (7, [1.0, 1.0, height]),
        (8, [-1.0, 1.0, height]),
    ])
}

#[test]
fn planar_loop_containment_selects_one_outer_boundary() {
    let outer = square_loop(9, 1);
    let inner = square_loop(9, 5);
    let incidences = square_incidences();
    let incidence = incidences
        .iter()
        .map(|binding| (binding.half_edge, binding))
        .collect::<BTreeMap<_, _>>();
    let points = nested_square_points(0.0);
    let plane = PlaneEquation {
        origin: [0.0; 3],
        normal: [0.0, 0.0, 1.0],
    };

    let ordered = ordered_planar_face_loops(vec![&inner, &outer], plane, &incidence, &points)
        .expect("unique outer loop");
    assert_eq!(ordered[0].half_edges()[0].curve_id, 1);
    assert_eq!(ordered[1].half_edges()[0].curve_id, 5);

    let disjoint_points = points
        .into_iter()
        .map(|(id, mut point)| {
            if id >= 5 {
                point[0] += 10.0;
            }
            (id, point)
        })
        .collect::<BTreeMap<_, _>>();
    assert!(
        ordered_planar_face_loops(vec![&outer, &inner], plane, &incidence, &disjoint_points,)
            .is_none()
    );
    assert_eq!(
        ordered_face_loops(&[&outer], None, &incidence, &disjoint_points),
        Some(vec![&outer])
    );
    assert!(ordered_face_loops(&[&outer, &inner], None, &incidence, &disjoint_points).is_none());
}

#[test]
fn planar_loop_containment_derives_plane_from_solved_boundary_vertices() {
    let outer = square_loop(9, 1);
    let inner = square_loop(9, 5);
    let incidences = square_incidences();
    let incidence = incidences
        .iter()
        .map(|binding| (binding.half_edge, binding))
        .collect::<BTreeMap<_, _>>();
    let points = nested_square_points(4.0);

    let ordered = ordered_face_loops(&[&inner, &outer], None, &incidence, &points)
        .expect("boundary vertices prove a unique plane");
    assert_eq!(ordered[0].half_edges()[0].curve_id, 1);
    assert_eq!(ordered[1].half_edges()[0].curve_id, 5);

    let non_planar = points
        .into_iter()
        .map(|(id, mut point)| {
            if id == 8 {
                point[2] += 1.0;
            }
            (id, point)
        })
        .collect::<BTreeMap<_, _>>();
    assert!(ordered_face_loops(&[&outer, &inner], None, &incidence, &non_planar).is_none());
}
