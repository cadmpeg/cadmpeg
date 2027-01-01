// SPDX-License-Identifier: Apache-2.0
use std::f64::consts::PI;

use cadmpeg_ir::design::ops::sheet_metal::BendPosition;
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::math::{Point2, Point3};

use super::super::tests::cube_with_fold;
use super::{against, open_ends};
use crate::resolved_features::hems::Fold;

/// The outer cylinder of radius 10 about the x axis touches the plane z = 10 of the cube.
#[test]
fn the_fold_is_placed_by_the_end_of_the_sheet_it_reaches() {
    let solid = cube_with_fold(10.0);
    let brep = TopologyRecords::new(&solid.geometry);
    let fold = Fold {
        bend: "bend".into(),
        source: 36,
        radius: 0.005,
        angle: PI,
    };
    let place = |ends: &[[f64; 3]]| {
        let ends = ends
            .iter()
            .map(|[x, y, z]| Point3::new(*x, *y, *z))
            .collect::<Vec<_>>();
        against(&brep, &solid.geometry.faces[0].id, &fold, &ends)
    };
    assert_eq!(place(&[[3.0, 0.0, 10.0]]), Some(BendPosition::AtEdge));
    assert_eq!(
        place(&[[3.0, 10.0, 5.0]]),
        Some(BendPosition::TangentToSide)
    );
    assert_eq!(
        place(&[[3.0, -10.0, 10.0], [3.0, -90.0, 10.0]]),
        Some(BendPosition::TangentToSide)
    );
    assert_eq!(place(&[[3.0, 4.0, 10.0]]), None);
    assert_eq!(place(&[[3.0, 10.0, 2.0]]), None);
    assert_eq!(place(&[[3.0, 0.0, 10.0], [3.0, 10.0, 10.0]]), None);
}

#[test]
fn a_profile_of_joined_lines_has_the_two_ends_that_meet_no_line() {
    let at = Point2::new;
    let lines = [at(0.0, 0.0), at(5.0, 0.0), at(5.0, 3.0), at(5.0, 0.0)];
    let ends = open_ends(&lines).collect::<Vec<_>>();
    assert_eq!(ends, [at(0.0, 0.0), at(5.0, 3.0)]);
    let ring = [
        at(0.0, 0.0),
        at(5.0, 0.0),
        at(5.0, 0.0),
        at(5.0, 3.0),
        at(5.0, 3.0),
        at(0.0, 0.0),
    ];
    assert_eq!(open_ends(&ring).count(), 0);
}
