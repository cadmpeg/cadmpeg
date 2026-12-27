// SPDX-License-Identifier: Apache-2.0
//! Bodies with faces on cylinders across the Sketch normal.

use super::{block, body, edge_sample, middle_cell, picked_from, row, Block};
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
