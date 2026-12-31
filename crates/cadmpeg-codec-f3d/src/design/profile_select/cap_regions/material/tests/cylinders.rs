// SPDX-License-Identifier: Apache-2.0
//! Bodies with faces on cylinders across the Sketch normal.

use super::{
    around_a_strip, block, body, edge_sample, middle_cell, over_all, picked_from, row, step_beside,
    with_own_body, Block, OFF, PART,
};
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCurveAxis, AsmHistoricalCylinder, AsmHistoricalEnvelope, AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::math::{Point3, Vector3};

/// The edges of the lower and of the upper end of a block: the two along y at
/// the low and the high x, then the two along x at the near and the far y.
const ENDS: [([i64; 2], [i64; 2]); 2] = [([500, 502], [503, 501]), ([507, 505], [504, 506])];

/// Puts one end of `block` on a cylinder along y. Its axis lies half the width
/// of the block inside the end.
fn round(topology: &mut AsmHistoricalTopology, block: Block, is_top: bool) {
    let base = block.slot * 1000;
    let face = base + i64::from(is_top);
    let half = 0.5 * (block.x[1] - block.x[0]);
    let middle = 0.5 * (block.x[0] + block.x[1]);
    let radius = half * std::f64::consts::SQRT_2;
    let (end, outward) = if is_top {
        (block.tops[0], 1.0)
    } else {
        (block.bottom, -1.0)
    };
    let center = end - outward * half;
    topology
        .surface_planes
        .retain(|plane| plane.surface != face + 300);
    topology.surface_cylinders.push(AsmHistoricalCylinder {
        surface: face + 300,
        origin: Point3::new(middle, 0.0, center),
        axis: Vector3::new(0.0, 1.0, 0.0),
        radius,
    });
    let (along, across) = ENDS[usize::from(is_top)];
    let mut samples = Vec::new();
    for (edge, x) in along.into_iter().zip(block.x) {
        samples.push((edge, Point3::new(x, 0.5, end)));
    }
    for (edge, y) in across.into_iter().zip(block.y) {
        samples.push((edge, Point3::new(middle, y, center + outward * radius)));
        set_axis(
            topology,
            base + edge,
            Point3::new(middle, y, center),
            Vector3::new(0.0, 1.0, 0.0),
        );
    }
    samples.sort_by_key(|(edge, _)| *edge);
    for (edge, interior) in samples {
        topology
            .edge_samples
            .push(edge_sample(base + edge, interior, None));
    }
}

fn set_axis(topology: &mut AsmHistoricalTopology, edge: i64, origin: Point3, direction: Vector3) {
    for axis in &mut topology.curve_axes {
        if axis.curve == edge + 100 {
            *axis = AsmHistoricalCurveAxis {
                curve: axis.curve,
                origin,
                direction,
            };
        }
    }
}

/// A Cut takes the middle block, after `change` of the body before it.
fn cut_of(
    change: impl Fn(&mut AsmHistoricalTopology, Block),
) -> Option<Vec<std::collections::BTreeSet<String>>> {
    let mut blocks = row([[-3.0, 3.0]; 2]);
    blocks[1] = block(12, [1.0, 2.0], -1.0, 1.0);
    let mut full = body(&blocks);
    change(&mut full, blocks[1]);
    picked_from(
        [full, body(&[blocks[0], blocks[2]])],
        DesignExtrudeOperation::Cut,
    )
}

#[test]
fn a_round_end_across_the_normal_shows_the_material_that_a_cut_removes() {
    for is_top in [false, true] {
        assert_eq!(
            cut_of(|topology, block| round(topology, block, is_top)),
            Some(middle_cell()),
            "top {is_top}"
        );
    }
}

/// The top of the block ends at y 1 in a curve that bulges to y 0.9 and that
/// is no line or circle on the plane of the Sketch.
#[test]
fn a_plane_is_read_outside_the_box_of_an_edge_that_is_not() {
    let far = 12_506;
    let shown = |box_from: Option<f64>| {
        cut_of(|topology, _| {
            set_axis(
                topology,
                far,
                Point3::new(1.5, 1.0, 1.0),
                Vector3::new(0.0, 1.0, 1.0),
            );
            topology
                .edge_samples
                .push(edge_sample(far, Point3::new(1.5, 0.9, 1.0), None));
            if let Some(y) = box_from {
                topology.edge_envelopes.push(AsmHistoricalEnvelope {
                    entity: far,
                    boundary: Vec::new(),
                    low: Point3::new(1.0, y, 1.0),
                    high: Point3::new(2.0, 1.0, 1.0),
                });
            }
        })
    };
    assert_eq!(shown(Some(0.9)), Some(middle_cell()));
    assert_eq!(shown(Some(0.0)), None);
    assert_eq!(shown(None), None);
}

fn rounded(
    states: [AsmHistoricalTopology; 2],
    block: Block,
    ends: &[bool],
) -> [AsmHistoricalTopology; 2] {
    states.map(|mut topology| {
        for is_top in ends {
            round(&mut topology, block, *is_top);
        }
        topology
    })
}

fn outer_cells() -> [Block; 2] {
    [
        block(11, [0.0, 1.0], -1.0, 5.0),
        block(13, [2.0, 3.0], -1.0, 5.0),
    ]
}

/// Over a part of the middle cell the Cut takes the heights up to 0.5 alone,
/// and a bar with a round top stands over them.
#[test]
fn a_round_bar_that_a_cut_leaves_in_its_reach_refuses_the_region() {
    let [first, last] = outer_cells();
    for (bottom, expected) in [(2.4, None), (12.4, Some(middle_cell()))] {
        let bar = block(14, PART, bottom, bottom + 0.2);
        let full = body(&[
            first,
            block(12, [1.0, PART[0]], 0.0, 5.0),
            last,
            bar,
            block(16, PART, 0.0, 0.5),
        ]);
        let states = rounded([full, body(&[first, last, bar])], bar, &[true]);
        assert_eq!(
            picked_from(states, DesignExtrudeOperation::Cut),
            expected,
            "{bottom}"
        );
    }
}

/// No edge of the middle cell has its middle over the strip.
#[test]
fn a_strip_with_a_round_top_inside_a_region_refuses_it() {
    let x = [1.2, 1.3];
    let strip = block(14, x, -2.0, 12.0);
    let states = |outer| {
        let states = step_beside(&around_a_strip(x), &[strip], outer, over_all(OFF));
        rounded(states, strip, &[true])
    };
    assert_eq!(picked_from(states(5.0), DesignExtrudeOperation::Cut), None);
    let [full, open] = states(2.0);
    assert_eq!(
        picked_from([open, full], DesignExtrudeOperation::Join),
        Some(middle_cell())
    );
}

/// The top of the strip has two edges on the same chord.
#[test]
fn a_strip_whose_top_has_two_unread_edges_refuses_its_region() {
    let x = [1.2, 1.3];
    let strip = block(14, x, -2.0, 12.0);
    let mut states = step_beside(&around_a_strip(x), &[strip], 5.0, over_all(OFF));
    for topology in &mut states {
        for ring in &mut topology.loop_coedges {
            if ring.owner_ref == 14_401 {
                ring.member_refs = vec![14_504, 14_505];
            }
        }
        for (edge, ends, interior) in [
            (14_504, [14_104, 14_106], Point3::new(1.29, 0.1, 12.0)),
            (14_505, [14_106, 14_104], Point3::new(1.21, 0.9, 12.0)),
        ] {
            for row in &mut topology.edge_vertices {
                if row.edge == edge {
                    [row.start_vertex, row.end_vertex] = ends;
                }
            }
            set_axis(
                topology,
                edge,
                Point3::new(1.25, 0.5, 12.0),
                Vector3::new(0.0, 1.0, 1.0),
            );
            topology
                .edge_samples
                .push(edge_sample(edge, interior, None));
            topology.edge_envelopes.push(AsmHistoricalEnvelope {
                entity: edge,
                boundary: Vec::new(),
                low: Point3::new(x[0], 0.0, 12.0),
                high: Point3::new(x[1], 1.0, 12.0),
            });
        }
    }
    assert_eq!(picked_from(states, DesignExtrudeOperation::Cut), None);
}

/// The Cut takes a bar with two round ends over a part of the middle cell,
/// under the box of a face that is not read.
#[test]
fn a_change_between_round_ends_without_a_direction_shows_nothing() {
    let bar = block(16, PART, 1.0, 4.0);
    let step = [block(12, [1.0, PART[0]], 0.0, 5.0), bar];
    let [mut full, open] = step_beside(&step, &[], 5.0, over_all(OFF));
    for is_top in [false, true] {
        round(&mut full, bar, is_top);
    }
    assert_eq!(
        picked_from([full, open], DesignExtrudeOperation::Cut),
        Some(middle_cell())
    );
}

/// The Cut also takes a narrow bar with two round ends over the first cell.
#[test]
fn a_round_bar_that_changes_off_the_picked_region_shows_no_region() {
    let [first, last] = outer_cells();
    let bar = block(16, [0.2, 0.3], 7.0, 8.0);
    let mut full = body(&[first, block(12, [1.0, 2.0], -1.0, 5.0), last, bar]);
    for is_top in [false, true] {
        round(&mut full, bar, is_top);
        full.face_envelopes.push(AsmHistoricalEnvelope {
            entity: 16_000 + i64::from(is_top),
            boundary: Vec::new(),
            low: Point3::new(0.2, 0.0, 6.9),
            high: Point3::new(0.3, 1.0, 8.1),
        });
    }
    let open = body(&[first, last]);
    assert_eq!(picked_from([full, open], DesignExtrudeOperation::Cut), None);
}

/// A Cut that takes the middle cell from -1 to 6 leaves a bar between two round
/// ends there, and a Join that fills the cell leaves air between two of them.
#[test]
fn what_a_step_leaves_between_two_round_ends_refuses_the_region() {
    let [first, last] = outer_cells();
    let whole = block(14, [1.0, 2.0], -1.0, 6.0);
    let bar = block(15, [1.0, 2.0], 0.0, 5.0);
    let lower = block(15, [1.0, 2.0], -1.0, 1.0);
    let upper = block(16, [1.0, 2.0], 4.0, 6.0);
    let shown = |before: &[Block], after: &[Block], ends: &[(Block, bool)], operation| {
        let mut result = body(after);
        for (part, is_top) in ends {
            round(&mut result, *part, *is_top);
        }
        picked_from([body(before), result], operation)
    };
    let full = [first, last, whole];
    let open = [first, last];
    let cut = DesignExtrudeOperation::Cut;
    let join = DesignExtrudeOperation::Join;
    assert_eq!(shown(&full, &open, &[], cut), Some(middle_cell()));
    assert_eq!(shown(&open, &full, &[], join), Some(middle_cell()));
    let ends = [(bar, false), (bar, true)];
    assert_eq!(shown(&full, &[first, last, bar], &ends, cut), None);
    let ends = [(lower, true), (upper, false)];
    let parts = [first, last, lower, upper];
    assert_eq!(shown(&open, &parts, &ends, join), None);
}

/// The Cut takes a part of the middle cell from each of two bodies. The second
/// body has a round top.
#[test]
fn a_bar_with_round_ends_in_one_of_two_changed_bodies_refuses_the_region() {
    let [first, last] = outer_cells();
    let own = block(15, [1.4, 2.0], -1.0, 6.0);
    let beside = block(16, [6.0, 7.0], -1.0, 6.0);
    let bar = block(17, [1.4, 2.0], 0.0, 5.0);
    let bodies = |blocks: &[Block], own: &[Block], round_ends: &[(Block, bool)]| {
        let mut topology = body(&[blocks, own].concat());
        for (part, is_top) in round_ends {
            round(&mut topology, *part, *is_top);
        }
        let slots = own.iter().map(|block| block.slot).collect::<Vec<_>>();
        with_own_body(topology, &slots)
    };
    let shown = |left: &[Block], round_ends: &[(Block, bool)]| {
        let part = block(14, [1.0, 1.4], -1.0, 6.0);
        let before = bodies(&[first, last, part], &[own, beside], &[(own, true)]);
        let after = bodies(&[first, last], &[&[beside], left].concat(), round_ends);
        picked_from([before, after], DesignExtrudeOperation::Cut)
    };
    assert_eq!(shown(&[], &[]), Some(middle_cell()));
    assert_eq!(shown(&[bar], &[(bar, false), (bar, true)]), None);
}
