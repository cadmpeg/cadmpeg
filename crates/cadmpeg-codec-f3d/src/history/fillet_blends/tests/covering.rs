// SPDX-License-Identifier: Apache-2.0
//! Blends whose supports share several edges along the blend axis.

use super::{blends, input, output, proven, x, z};
use crate::history::fillet_blends::FastSet;
use crate::history::fillet_blends::{
    consumption_conflicts, transition_blends, Blend, Found, SharedEdge,
};
use crate::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCurveAxis, AsmHistoricalEdge,
    AsmHistoricalEdgeSample, AsmHistoricalPoint, AsmHistoricalTopology,
};
use crate::test_support::history::face_edge_transition;
use cadmpeg_ir::math::Point3;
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
    two.edge_samples.push(AsmHistoricalEdgeSample::compact(
        18,
        Point3::new(0.0, 0.0, 0.0),
        Some(z()),
    ));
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
        output.edge_samples.push(AsmHistoricalEdgeSample::compact(
            edge,
            Point3::new(0.0, 0.0, height),
            Some(x()),
        ));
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
    let replaced = |edges: &[i64]| edges.iter().copied().collect::<FastSet<_>>();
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
