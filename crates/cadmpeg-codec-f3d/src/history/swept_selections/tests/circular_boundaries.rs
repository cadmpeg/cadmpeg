// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::profiles::SketchProfileBoundaryUse;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use std::f64::consts::{PI, TAU};

fn usage(name: usize, range: [f64; 2], reversed: bool) -> SketchProfileBoundaryUse {
    SketchProfileBoundaryUse {
        entity: curve(name),
        parameter_range: DirectedParameterRange::new(range).unwrap(),
        reversed,
    }
}

#[test]
fn complete_circular_outer_and_hole_rings_project_from_nonzero_seams() {
    let mut outer = circle(0);
    outer.geometry = SketchGeometry::circle(
        Point2::new(0.0, 0.0),
        cadmpeg_ir::scalar::Length::new(3.0).unwrap(),
    )
    .unwrap();
    let entities = [outer, circle(1)];
    let seam = PI / 4.0;
    let outer = vec![
        usage(0, [seam, seam + PI], false),
        usage(0, [seam + PI, seam + TAU], false),
    ];
    let hole = vec![
        usage(1, [seam + PI, seam + TAU], true),
        usage(1, [seam, seam + PI], true),
    ];
    let region = SketchProfileRegion::trimmed(outer, vec![hole]).unwrap();
    let profile = PlanarProfileRef::sketch_regions(sketch(1).id, vec![region]).unwrap();
    let Some(DesignSelectedProfile::Regions(selected)) =
        bound(profile, None, sketch(1), &entities).profile
    else {
        panic!("complete circular boundaries");
    };
    assert_eq!(selected.regions.len(), 1);
    assert_eq!(selected.regions[0].outer, boundary(&[0]));
    assert_eq!(selected.regions[0].holes, vec![boundary(&[1])]);
}

#[test]
fn circular_boundary_can_have_more_than_two_uses_and_cross_the_list_start() {
    let entities = [circle(0)];
    for reversed in [false, true] {
        let mut ring = vec![
            usage(0, [0.0, PI / 2.0], reversed),
            usage(0, [PI / 2.0, PI], reversed),
            usage(0, [PI, TAU], reversed),
        ];
        if reversed {
            ring.reverse();
        }
        ring.rotate_left(1);
        let normalized = whole_circle_boundary(&ring, &entities);
        assert_eq!(normalized, vec![usage(0, [0.0, TAU], reversed)]);
    }
}

#[test]
fn gaps_overlaps_repeated_turns_and_wrong_traversal_keep_their_intervals() {
    let entities = [circle(0)];
    for ring in [
        vec![usage(0, [0.0, PI], false), usage(0, [PI + 0.1, TAU], false)],
        vec![usage(0, [0.0, PI + 0.1], false), usage(0, [PI, TAU], false)],
        vec![usage(0, [0.0, TAU], false), usage(0, [0.0, TAU], false)],
        vec![usage(0, [0.0, PI], false), usage(0, [PI, TAU], true)],
        vec![
            usage(0, [0.0, PI / 2.0], false),
            usage(0, [PI, TAU], false),
            usage(0, [PI / 2.0, PI], false),
        ],
    ] {
        assert_eq!(whole_circle_boundary(&ring, &entities), ring);
    }
}
