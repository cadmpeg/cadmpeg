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
