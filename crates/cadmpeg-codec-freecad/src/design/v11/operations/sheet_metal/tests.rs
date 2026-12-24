// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::ops::sheet_metal::{BendLineFace, BendZone, LineSide, RadiusSide};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::units::UnitVector3;

use super::is_open_chain;
use super::shown::{Cylinder, Flat, Fold, Sheet, Wall, WallPlace};

const UP: UnitVector3 = UnitVector3::Z_AXIS;
const X: UnitVector3 = UnitVector3::X_AXIS;

fn flat(origin: [f64; 3], normal: UnitVector3, vertices: &[[f64; 3]]) -> Flat {
    Flat {
        origin: origin.into(),
        normal,
        vertices: vertices.iter().copied().map(Point3::from).collect(),
    }
}

/// A profile that runs 50 mm along x and then turns toward +y, seen against
/// its normal z. Its sheet is 2 mm thick, 40 mm long, and has bend radius 1.
fn wall() -> Wall {
    Wall {
        start: Point3::new(0.0, 0.0, 0.0),
        end: Point3::new(50.0, 0.0, 0.0),
        normal: UP,
        thickness: 2.0,
        radius: 1.0,
        extent: [0.0, 40.0],
        bent: true,
    }
}

/// The sheet of a wall whose faces along x lie at `sides`, from `extent[0]` to
/// `extent[1]`, with a bend cylinder of radius 1 about y = `axis`.
fn wall_sheet(sides: [f64; 2], extent: [f64; 2], axis: f64) -> Sheet {
    let away = UnitVector3::Y_AXIS;
    Sheet {
        flats: sides
            .iter()
            .map(|side| flat([10.0, *side, 0.0], away, &[]))
            .collect(),
        cylinders: vec![Cylinder {
            origin: Point3::new(49.0, axis, 7.0),
            axis: UP,
            radius: 1.0,
        }],
        vertices: extent
            .iter()
            .map(|at| Point3::new(0.0, sides[0], *at))
            .collect(),
    }
}

#[test]
fn a_wall_lies_where_its_flat_faces_lie() {
    // The turn is to the left, so the bend axis is left of the sheet, one
    // inner radius from the nearer face.
    for (sides, axis, place) in [
        ([0.0, 2.0], 3.0, WallPlace::Left),
        ([0.0, -2.0], 1.0, WallPlace::Right),
        ([1.0, -1.0], 2.0, WallPlace::Middle),
    ] {
        let shown = wall_sheet(sides, [0.0, 40.0], axis)
            .wall(&wall())
            .expect("a shown wall");
        assert_eq!(shown.place, place);
        assert_eq!(shown.radius_side, Some(RadiusSide::Inside));
    }
}

#[test]
fn a_radius_to_the_farther_face_is_the_outer_radius() {
    let wall = Wall {
        radius: 3.0,
        ..wall()
    };
    let mut sheet = wall_sheet([0.0, -2.0], [0.0, 40.0], 1.0);
    sheet.cylinders[0].radius = 3.0;
    assert_eq!(
        sheet.wall(&wall).expect("a shown wall").radius_side,
        Some(RadiusSide::Outside)
    );
}

#[test]
fn a_profile_with_no_corner_shows_no_radius_side() {
    let mut sheet = wall_sheet([0.0, 2.0], [0.0, 40.0], 3.0);
    sheet.cylinders.clear();
    assert!(sheet.wall(&wall()).is_err());
    let shown = sheet
        .wall(&Wall {
            bent: false,
            ..wall()
        })
        .expect("a shown wall");
    assert_eq!(shown.place, WallPlace::Left);
    assert_eq!(shown.radius_side, None);
}

#[test]
fn a_wall_that_its_body_contradicts_is_not_shown() {
    // The other direction, another thickness, and faces on both sides.
    assert!(wall_sheet([0.0, 2.0], [-40.0, 0.0], 3.0)
        .wall(&wall())
        .is_err());
    assert!(wall_sheet([0.0, 2.5], [0.0, 40.0], 3.0)
        .wall(&wall())
        .is_err());
    let mut sheet = wall_sheet([0.0, 2.0], [0.0, 40.0], 3.0);
    sheet
        .flats
        .push(flat([0.0, -2.0, 0.0], UnitVector3::Y_AXIS, &[]));
    assert!(sheet.wall(&wall()).is_err());
}

const BEND_LINE_Y: f64 = 57.0;
const NEUTRAL_FACTOR: f64 = 0.44;

/// A fold by `angle` about a line along x at y = 57 on the top z = 2 of a 2 mm
/// sheet, with inner radius 1.
fn fold(angle: f64) -> Fold {
    Fold {
        start: Point3::new(0.0, BEND_LINE_Y, 2.0),
        end: Point3::new(100.0, BEND_LINE_Y, 2.0),
        normal: UP,
        angle,
        radius: 1.0,
        neutral_factor: NEUTRAL_FACTOR,
    }
}

/// The sheet that `fold(angle)` leaves: flat below y = 57 less `setback`, then
/// bent toward `face`.
fn fold_sheet(angle: f64, face: BendLineFace, setback: f64) -> Sheet {
    let y = BEND_LINE_Y - setback;
    let (sin, cos) = angle.sin_cos();
    // The bend axis is one inner radius beyond the inner face. The top beyond
    // the bend is turned with it about that axis.
    let (axis, normal) = match face {
        BendLineFace::Inner => (3.0, Vector3::new(0.0, -sin, cos)),
        BendLineFace::Outer => (-1.0, Vector3::new(0.0, sin, cos)),
    };
    let reach = 2.0 - axis;
    Sheet {
        flats: vec![
            flat([0.0, 0.0, 2.0], UP, &[[0.0, 0.0, 2.0], [100.0, y, 2.0]]),
            flat(
                [0.0, 0.0, 0.0],
                UP.negated(),
                &[[0.0, 0.0, 0.0], [100.0, y, 0.0]],
            ),
            flat(
                [
                    0.0,
                    normal.y.mul_add(reach, y),
                    normal.z.mul_add(reach, axis),
                ],
                UnitVector3::new(normal).expect("a unit normal"),
                &[],
            ),
        ],
        cylinders: vec![Cylinder {
            origin: Point3::new(30.0, y, axis),
            axis: X,
            radius: 1.0,
        }],
        vertices: Vec::new(),
    }
}

#[test]
fn a_fold_shows_its_zone_its_face_and_its_fixed_side() {
    for angle in [0.5_f64, std::f64::consts::FRAC_PI_2, 2.0] {
        // §8: the bend takes angle × (radius + factor × thickness) of flat.
        let developed = angle * (1.0 + NEUTRAL_FACTOR * 2.0);
        for (setback, zone) in [
            (0.0, BendZone::MovingSide),
            (developed / 2.0, BendZone::Centered),
            (developed, BendZone::FixedSide),
        ] {
            for face in [BendLineFace::Inner, BendLineFace::Outer] {
                let shown = fold_sheet(angle, face, setback)
                    .fold(&fold(angle))
                    .expect("a shown fold");
                assert_eq!(shown.zone, zone);
                assert_eq!(shown.line_face, face);
                // d × m = x × z = −y.
                assert_eq!(shown.fixed_side, LineSide::Left);
            }
        }
    }
}

#[test]
fn a_line_that_runs_back_has_the_other_side_fixed() {
    let angle = 1.0;
    let fold = fold(angle);
    let shown = fold_sheet(angle, BendLineFace::Inner, 0.0)
        .fold(&Fold {
            start: fold.end,
            end: fold.start,
            ..fold
        })
        .expect("a shown fold");
    assert_eq!(shown.fixed_side, LineSide::Right);
}

#[test]
fn a_fold_that_its_body_contradicts_is_not_shown() {
    let angle = 1.0;
    // The supplement of the angle, a position that no zone gives, and a sheet
    // that is flat on both sides of the line.
    let sheet = fold_sheet(angle, BendLineFace::Inner, 0.0);
    assert!(sheet.fold(&fold(std::f64::consts::PI - angle)).is_err());
    let sheet = fold_sheet(angle, BendLineFace::Inner, 0.3);
    assert!(sheet.fold(&fold(angle)).is_err());
    let mut sheet = fold_sheet(angle, BendLineFace::Inner, 0.0);
    sheet.flats[0]
        .vertices
        .push(Point3::new(0.0, BEND_LINE_Y + 9.0, 2.0));
    assert!(sheet.fold(&fold(angle)).is_err());
}

#[test]
fn an_open_chain_has_two_free_ends() {
    let point = Point2::new;
    let chain = [
        [point(0.0, 0.0), point(50.0, 0.0)],
        [point(80.0, 30.0), point(50.0, 30.0)],
        [point(50.0, 0.0), point(50.0, 30.0)],
    ];
    assert!(is_open_chain(&chain));
    assert!(is_open_chain(&chain[..1]));
    assert!(!is_open_chain(&chain[..2]));
    assert!(!is_open_chain(&[]));
    let closing = [point(80.0, 30.0), point(0.0, 0.0)];
    assert!(!is_open_chain(&[chain[0], chain[1], chain[2], closing]));
    let branch = [point(50.0, 0.0), point(90.0, 0.0)];
    assert!(!is_open_chain(&[chain[0], chain[2], branch]));
}
