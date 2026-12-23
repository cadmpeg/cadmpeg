// SPDX-License-Identifier: Apache-2.0
//! Blends whose supports share several edges along the blend axis.

use super::{
    bind_unbound, blends, history_between, input, line, native, output, proven, slots, x, y, z,
    SCOPE_ID,
};
use crate::history::fillet_blends::{
    consumption_conflicts, transition_blends, Blend, Found, SharedEdge,
};
use crate::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCurveAxis, AsmHistoricalCylinder, AsmHistoricalEdge,
    AsmHistoricalEdgeSample, AsmHistoricalOptionalCarrierBinding, AsmHistoricalPoint,
    AsmHistoricalSurfaceAxis, AsmHistoricalSurfaceRadius, AsmHistoricalTopology,
};
use crate::loss::F3dLossCode;
use crate::test_support::history::face_edge_transition;
use crate::test_support::history::single_loop_faces;
use cadmpeg_ir::math::Point3;
use std::collections::HashSet;

/// Give edge `edge` end points at heights `start` and `end` on the z axis.
fn ends(topology: &mut AsmHistoricalTopology, edge: i64, [start, end]: [f64; 2]) {
    let (start_vertex, end_vertex) = (1_000 * edge + 1, 1_000 * edge + 2);
    topology.edge_vertices.push(AsmHistoricalEdge {
        edge,
        start_vertex,
        end_vertex,
    });
    for (vertex, height) in [(start_vertex, start), (end_vertex, end)] {
        topology.vertex_points.push(AsmHistoricalCarrierBinding {
            entity: vertex,
            carrier: vertex + 500,
        });
        topology.point_positions.push(AsmHistoricalPoint {
            point: vertex + 500,
            position: Point3::new(0.0, 0.0, height),
        });
    }
}

/// `input(z())` with edge 18, which faces 10 and 12 share, also along z, and
/// the end points of edges 17 and 18 at the heights `span_17` and `span_18`.
fn two_along(span_17: [f64; 2], span_18: [f64; 2]) -> AsmHistoricalTopology {
    let mut two = input(z());
    two.edge_samples.retain(|sample| sample.edge != 18);
    two.curve_axes.retain(|axis| axis.curve != 118);
    two.edge_samples.push(AsmHistoricalEdgeSample {
        bounds: None,
        edge: 18,
        interior: Point3::new(0.0, 0.0, 0.0),
        tangent: Some(z()),
        carrier: None,
    });
    two.curve_axes.push(AsmHistoricalCurveAxis {
        curve: 118,
        origin: Point3::new(0.0, 0.0, 0.0),
        direction: z(),
    });
    ends(&mut two, 17, span_17);
    ends(&mut two, 18, span_18);
    two
}

/// `output()` whose blend boundary edges 30, 31, and 32 have interior points
/// at heights 0, 4, and 2: the blend's axial extent spans heights 0 to 4.
fn spanned_output() -> AsmHistoricalTopology {
    let mut output = output();
    for (edge, height) in [(30, 0.0), (31, 4.0), (32, 2.0)] {
        output.edge_samples.push(AsmHistoricalEdgeSample {
            bounds: None,
            edge,
            interior: Point3::new(0.0, 0.0, height),
            tangent: Some(x()),
            carrier: None,
        });
    }
    output
}

/// The blend of `spanned_output()` that reads edge 17 from the shared edges
/// 17, which covers the extent, and 18, each with its deletion status.
fn covering_reading(deleted_17: bool, deleted_18: bool) -> Vec<Blend> {
    vec![Blend {
        radius: 3.0,
        edge: 17,
        found: Found::Covering {
            shared: vec![
                SharedEdge {
                    edge: 17,
                    covers: true,
                    deleted: deleted_17,
                },
                SharedEdge {
                    edge: 18,
                    covers: false,
                    deleted: deleted_18,
                },
            ],
        },
    }]
}

#[test]
fn a_blend_whose_supports_share_several_edges_along_its_spine_replaces_the_one_that_covers_it() {
    for (span_17, span_18) in [
        ([0.0, 4.0], [2.0, 4.0]),
        ([4.0, 0.0], [2.0, 4.0]),
        ([-1.0, 5.0], [0.0, 3.0]),
        ([0.0, 4.0], [-1.0, 3.0]),
        ([1.0e-7, 4.0 - 1.0e-7], [2.0, 4.0]),
    ] {
        assert_eq!(
            blends(&two_along(span_17, span_18), &spanned_output()),
            Some(covering_reading(true, true)),
            "edge 17 from {span_17:?}, edge 18 from {span_18:?}"
        );
    }
    assert_eq!(
        transition_blends(
            &face_edge_transition(&[20], &[17, 19]),
            &two_along([0.0, 4.0], [2.0, 4.0]),
            &spanned_output()
        ),
        Some(covering_reading(true, false)),
        "the transition keeps edge 18"
    );
    assert_eq!(
        blends(&two_along([2.0, 4.0], [0.0, 4.0]), &spanned_output()),
        Some(vec![Blend {
            radius: 3.0,
            edge: 18,
            found: Found::Covering {
                shared: vec![
                    SharedEdge {
                        edge: 17,
                        covers: false,
                        deleted: true,
                    },
                    SharedEdge {
                        edge: 18,
                        covers: true,
                        deleted: true,
                    },
                ],
            },
        }]),
        "edge 18 covers the extent"
    );
}

#[test]
fn a_blend_whose_shared_edges_along_its_spine_do_not_name_one_covering_edge_states_nothing() {
    for (span_17, span_18, reason) in [
        ([0.0, 3.5], [2.0, 4.0], "no edge covers the extent"),
        (
            [1.0e-5, 4.0],
            [2.0, 4.0],
            "edge 17 stops short of the low end",
        ),
        (
            [0.0, 4.0 - 1.0e-5],
            [2.0, 4.0],
            "edge 17 stops short of the high end",
        ),
        ([0.0, 4.0], [-1.0, 5.0], "both edges cover the extent"),
    ] {
        assert_eq!(
            blends(&two_along(span_17, span_18), &spanned_output()),
            None,
            "{reason}"
        );
    }
    assert_eq!(
        transition_blends(
            &face_edge_transition(&[20], &[18, 19]),
            &two_along([0.0, 4.0], [2.0, 4.0]),
            &spanned_output()
        ),
        None,
        "the transition keeps covering edge 17"
    );
}

#[test]
fn a_blend_whose_shared_edges_along_its_spine_lack_a_row_that_decides_the_cover_states_nothing() {
    let covered = || two_along([0.0, 4.0], [2.0, 4.0]);
    let mut unsampled = spanned_output();
    unsampled.edge_samples.retain(|sample| sample.edge != 32);
    let mut no_vertices = covered();
    no_vertices.edge_vertices.retain(|row| row.edge != 18);
    let mut two_vertex_rows = covered();
    two_vertex_rows.edge_vertices.push(AsmHistoricalEdge {
        edge: 18,
        start_vertex: 18_001,
        end_vertex: 18_002,
    });
    let mut no_point = covered();
    no_point.vertex_points.retain(|row| row.entity != 18_002);
    let mut two_points = covered();
    two_points.vertex_points.push(AsmHistoricalCarrierBinding {
        entity: 18_002,
        carrier: 17_502,
    });
    let mut no_position = covered();
    no_position
        .point_positions
        .retain(|row| row.point != 18_502);
    let mut two_positions = covered();
    two_positions.point_positions.push(AsmHistoricalPoint {
        point: 18_502,
        position: Point3::new(0.0, 0.0, 4.0),
    });
    let mut infinite = covered();
    infinite
        .point_positions
        .iter_mut()
        .find(|row| row.point == 18_502)
        .unwrap()
        .position = Point3::new(0.0, 0.0, f64::INFINITY);
    let mut unsampled_17 = covered();
    unsampled_17
        .edge_samples
        .iter_mut()
        .find(|sample| sample.edge == 17)
        .unwrap()
        .interior = Point3::new(f64::NAN, 0.0, 0.0);
    let mut other_radius = spanned_output();
    other_radius.surface_cylinders[0].radius = 3.5;
    let mut no_axis = spanned_output();
    no_axis.surface_cylinders[0].origin = Point3::new(f64::INFINITY, 3.0, 0.0);
    for (input, output, reason) in vec![
        (
            covered(),
            unsampled,
            "boundary edge 32 has no interior sample",
        ),
        (no_vertices, spanned_output(), "edge 18 has no vertex row"),
        (
            two_vertex_rows,
            spanned_output(),
            "edge 18 has two vertex rows",
        ),
        (
            no_point,
            spanned_output(),
            "a vertex of edge 18 has no point",
        ),
        (
            two_points,
            spanned_output(),
            "a vertex of edge 18 has two points",
        ),
        (
            no_position,
            spanned_output(),
            "a point of edge 18 has no position",
        ),
        (
            two_positions,
            spanned_output(),
            "a point of edge 18 has two positions",
        ),
        (
            infinite,
            spanned_output(),
            "a point of edge 18 is not finite",
        ),
        (
            unsampled_17,
            spanned_output(),
            "covering edge 17 has no finite interior sample",
        ),
        (
            covered(),
            other_radius,
            "the cylinder row has another radius",
        ),
        (covered(), no_axis, "the cylinder row has no finite origin"),
    ] {
        assert_eq!(blends(&input, &output), None, "{reason}");
    }
}

#[test]
fn a_covering_edge_within_the_blend_radius_of_the_axis_states_nothing() {
    let mut near = two_along([0.0, 4.0], [2.0, 4.0]);
    near.edge_samples
        .iter_mut()
        .find(|sample| sample.edge == 17)
        .unwrap()
        .interior = Point3::new(1.5, 1.5, 0.0);
    assert_eq!(blends(&near, &spanned_output()), None);
}

/// `spanned_output()` with a second blend face 21 on carrier 121, a cylinder
/// along z, that meets faces 10 and 12, which share edge 18.
fn second_blend_on_18() -> AsmHistoricalTopology {
    let mut output = single_loop_faces(&[
        (10, &[30, 33]),
        (11, &[31]),
        (12, &[32, 34]),
        (20, &[30, 31, 32]),
        (21, &[33, 34]),
    ]);
    for surface in [120, 121] {
        output.surface_cylinders.push(AsmHistoricalCylinder {
            surface,
            origin: Point3::new(3.0, 3.0, 0.0),
            axis: z(),
            radius: 3.0,
        });
        output.surface_radii.push(AsmHistoricalSurfaceRadius {
            surface,
            radius: 3.0,
        });
    }
    output.edge_samples = spanned_output().edge_samples;
    output
}

#[test]
fn a_blend_that_replaces_an_edge_that_a_covering_blend_consumes_states_nothing() {
    assert_eq!(
        transition_blends(
            &face_edge_transition(&[20, 21], &[17, 18, 19]),
            &two_along([0.0, 4.0], [2.0, 4.0]),
            &second_blend_on_18()
        ),
        None
    );
}

/// A torus blend face 20 on carrier 120 about the z axis meets faces 10, 11,
/// and 12. Its boundary edges 30, 31, and 32 have interior points at heights
/// 0, 4, and 2. In the input, faces 10 and 11 share edge 17, a circle about
/// the z axis from height 0 to 4, and edge 19 along x; face 12 owns edge 18,
/// a circle about the z axis from height 2 to 4, which face 10 shares when
/// `shared_18`.
fn torus(shared_18: bool) -> (AsmHistoricalTopology, AsmHistoricalTopology) {
    let mut input = if shared_18 {
        single_loop_faces(&[(10, &[17, 18, 19]), (11, &[17, 19]), (12, &[18])])
    } else {
        single_loop_faces(&[(10, &[17, 19]), (11, &[17, 19]), (12, &[18])])
    };
    for edge in [17, 18] {
        input.edges.push(edge);
        input.edge_curves.push(AsmHistoricalOptionalCarrierBinding {
            entity: edge,
            carrier: Some(100 + edge),
        });
        input.curve_axes.push(AsmHistoricalCurveAxis {
            curve: 100 + edge,
            origin: Point3::new(0.0, 0.0, 0.0),
            direction: z(),
        });
        input.edge_samples.push(AsmHistoricalEdgeSample {
            bounds: None,
            edge,
            interior: Point3::new(1.0, 0.0, 0.0),
            tangent: Some(y()),
            carrier: None,
        });
    }
    ends(&mut input, 17, [0.0, 4.0]);
    ends(&mut input, 18, [2.0, 4.0]);
    line(&mut input, 19, x());
    let mut output =
        single_loop_faces(&[(10, &[30]), (11, &[31]), (12, &[32]), (20, &[30, 31, 32])]);
    output.edge_samples = spanned_output().edge_samples;
    output.surface_axes.push(AsmHistoricalSurfaceAxis {
        surface: 120,
        origin: Point3::new(0.0, 0.0, 0.0),
        direction: z(),
    });
    output.surface_radii.push(AsmHistoricalSurfaceRadius {
        surface: 120,
        radius: 3.0,
    });
    (input, output)
}

#[test]
fn a_torus_blend_whose_supports_share_several_edges_along_its_spine_states_nothing() {
    let (input, output) = torus(false);
    assert_eq!(
        transition_blends(&face_edge_transition(&[20], &[17, 18, 19]), &input, &output),
        Some(vec![proven(3.0, 17)])
    );
    let (input, output) = torus(true);
    assert_eq!(
        transition_blends(&face_edge_transition(&[20], &[17, 18, 19]), &input, &output),
        None
    );
}

/// A covering blend of `edge` that consumes the deleted edge `consumed`.
fn consuming(edge: i64, consumed: i64) -> Blend {
    Blend {
        radius: 3.0,
        edge,
        found: Found::Covering {
            shared: vec![
                SharedEdge {
                    edge,
                    covers: true,
                    deleted: true,
                },
                SharedEdge {
                    edge: consumed,
                    covers: false,
                    deleted: true,
                },
            ],
        },
    }
}

#[test]
fn two_covering_blends_that_consume_one_edge_conflict() {
    let replaced = |edges: &[i64]| edges.iter().copied().collect::<HashSet<_>>();
    assert!(!consumption_conflicts(
        &[consuming(17, 18), consuming(19, 20)],
        &replaced(&[17, 19])
    ));
    assert!(consumption_conflicts(
        &[consuming(17, 18), consuming(19, 18)],
        &replaced(&[17, 19])
    ));
    assert!(consumption_conflicts(
        &[consuming(17, 18), proven(3.0, 18)],
        &replaced(&[17, 18])
    ));
    let mut kept = consuming(19, 18);
    if let Found::Covering { shared } = &mut kept.found {
        shared[1].deleted = false;
    }
    assert!(!consumption_conflicts(
        &[consuming(17, 18), kept],
        &replaced(&[17, 19])
    ));
}

#[test]
fn an_unbound_fillet_takes_a_covering_history_only_when_no_other_history_binds() {
    let proven = || history_between("f3d:proven", input(z()), output());
    // History rows are kept in slot order.
    let covering = |id: &str| {
        let mut input = two_along([0.0, 4.0], [2.0, 4.0]);
        input.curve_axes.sort_by_key(|axis| axis.curve);
        input.edge_samples.sort_by_key(|sample| sample.edge);
        history_between(id, input, spanned_output())
    };
    let unresolved = || history_between("f3d:unresolved", input(z()), input(z()));
    let history_notes = |bindings: &crate::history::fillet_blends::TreatmentBlendBindings| {
        bindings
            .notes
            .iter()
            .filter(|note| note.code == F3dLossCode::HistoricalEdgeHistoryInferred.kind())
            .map(|note| note.message.clone())
            .collect::<Vec<_>>()
    };

    // One history binds by a shared edge and the other through the covering
    // reading: the shared-edge history ranks first and binds.
    let (edges, bindings) = bind_unbound(&mut [proven(), covering("f3d:covering")]);
    assert_eq!(slots(&edges), ["17"]);
    assert_eq!(
        bindings.inferred_scope_histories,
        [(SCOPE_ID.to_owned(), "f3d:proven".to_owned())]
    );
    assert_eq!(
        history_notes(&bindings),
        ["feature f3d:test:feature#42: its scope has no bound history and 2 histories hold its state pair; its edges resolve without the covering reading only in f3d:proven, and through it in 1 other history."]
    );
    assert!(bindings
        .notes
        .iter()
        .all(|note| note.code != F3dLossCode::HistoricalFilletEdgeCovering.kind()));

    let (edges, bindings) = bind_unbound(&mut [unresolved(), covering("f3d:covering")]);
    assert_eq!(slots(&edges), ["17"]);
    assert_eq!(
        bindings.inferred_scope_histories,
        [(SCOPE_ID.to_owned(), "f3d:covering".to_owned())]
    );
    assert_eq!(
        history_notes(&bindings),
        ["feature f3d:test:feature#42: its scope has no bound history and 2 histories hold its state pair; its edges resolve only in f3d:covering, through the covering reading."]
    );
    assert!(bindings
        .notes
        .iter()
        .any(|note| note.code == F3dLossCode::HistoricalFilletEdgeCovering.kind()));

    let (edges, bindings) =
        bind_unbound(&mut [covering("f3d:covering"), covering("f3d:other-covering")]);
    assert_eq!(edges, native());
    assert!(bindings.inferred_scope_histories.is_empty());
}

#[test]
fn disjoint_blends_on_one_axis_replace_separate_shared_edges() {
    let mut input = single_loop_faces(&[(10, &[17, 18]), (11, &[17, 18])]);
    for (edge, span) in [(17, [0.0, 4.0]), (18, [6.0, 10.0])] {
        line(&mut input, edge, z());
        ends(&mut input, edge, span);
        input.edge_samples.last_mut().expect("line sample").interior =
            Point3::new(0.0, 0.0, f64::midpoint(span[0], span[1]));
    }
    let mut output = single_loop_faces(&[
        (10, &[30, 33]),
        (11, &[31, 34]),
        (20, &[30, 31]),
        (21, &[33, 34]),
    ]);
    for surface in [120, 121] {
        output.surface_cylinders.push(AsmHistoricalCylinder {
            surface,
            origin: Point3::new(3.0, 3.0, 0.0),
            axis: z(),
            radius: 3.0,
        });
        output.surface_radii.push(AsmHistoricalSurfaceRadius {
            surface,
            radius: 3.0,
        });
    }
    for (edge, height) in [(30, 0.0), (31, 4.0), (33, 6.0), (34, 10.0)] {
        output.edge_samples.push(AsmHistoricalEdgeSample {
            bounds: None,
            edge,
            interior: Point3::new(0.0, 0.0, height),
            tangent: Some(x()),
            carrier: None,
        });
    }
    let expected = [17, 18].map(|edge| Blend {
        radius: 3.0,
        edge,
        found: Found::Covering {
            shared: vec![SharedEdge {
                edge,
                covers: true,
                deleted: true,
            }],
        },
    });
    assert_eq!(
        transition_blends(&face_edge_transition(&[20, 21], &[17, 18]), &input, &output),
        Some(expected.to_vec())
    );
}

#[test]
fn one_intersecting_shared_edge_without_a_covering_edge_is_an_overlap_reading() {
    assert_eq!(
        blends(&two_along([0.0, 3.0], [6.0, 9.0]), &spanned_output()),
        Some(vec![Blend {
            radius: 3.0,
            edge: 17,
            found: Found::Overlapping
        }])
    );
    assert_eq!(
        blends(&two_along([6.0, 9.0], [10.0, 13.0]), &spanned_output()),
        None
    );
}

#[test]
fn the_overlap_reading_requires_one_blend_edge_per_constant_radius_member() {
    use crate::design::edge_resolve::group_edges::{GroupEdges, TreatmentSet, TreatmentSize};
    use crate::history::fillet_blends::{bind_fillet_groups, GroupBinding};
    let input = two_along([0.0, 3.0], [6.0, 9.0]);
    let output = spanned_output();
    let transition = face_edge_transition(&[20], &[17, 18, 19]);
    let feature = cadmpeg_ir::design::ids::FeatureId::mint("f3d:test:feature#42").unwrap();
    for members in [&[7][..], &[7, 8][..]] {
        for size in [TreatmentSize::Radius(3.0), TreatmentSize::Other] {
            let group = super::group(42, members);
            let mut sets = [TreatmentSet {
                group: Some(&group),
                edges: GroupEdges::Unread,
                size,
            }];
            let mut notes = Vec::new();
            let bound = bind_fillet_groups(
                &mut sets,
                &feature,
                1,
                (&transition, &input, &output),
                &mut notes,
            );
            if members.len() == 1 && size == TreatmentSize::Radius(3.0) {
                assert_eq!(bound, GroupBinding::BoundOverlapping);
                assert_eq!(sets[0].edges.complete(), Some((1, &[17][..])));
                assert_eq!(notes.len(), 1);
                assert_eq!(
                    notes[0].code.local_code(),
                    "history.fillet-edge-overlap-assumed"
                );
            } else {
                assert_eq!(bound, GroupBinding::Unbound);
                assert_eq!(sets[0].edges, GroupEdges::Unread);
                assert!(notes.is_empty());
            }
        }
    }
}
