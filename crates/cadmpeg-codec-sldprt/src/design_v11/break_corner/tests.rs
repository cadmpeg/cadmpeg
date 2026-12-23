// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::ops::sheet_metal::CornerBreak;
use cadmpeg_ir::math::{Point3, Vector3};

use super::{prove, proven, Carrier, Corner};

const SIZE: f64 = 2.0;

/// The corner at `x`, `0` of a sheet that lies at smaller x and larger y,
/// its thickness along z.
fn corner(x: f64) -> Corner {
    Corner {
        point: Point3::new(x, 0.0, 0.0),
        along: Vector3::new(0.0, 0.0, 1.0),
        normals: [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, -1.0, 0.0)],
    }
}

/// The cylinder that rounds [`corner`] of `x` by `radius`.
fn round(x: f64, radius: f64) -> Carrier {
    Carrier::Cylinder {
        point: Point3::new(x - radius, radius, 7.0),
        axis: Vector3::new(0.0, 0.0, -1.0),
        radius,
    }
}

/// The plane that cuts `leg` from both sides of [`corner`] of `x`.
fn chamfer(x: f64, leg: f64) -> Carrier {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    Carrier::Plane {
        point: Point3::new(x - leg, 0.0, 3.0),
        normal: Vector3::new(half, -half, 0.0),
    }
}

/// The planes of the two sides of [`corner`] of `x`.
fn sides(x: f64) -> [Carrier; 2] {
    corner(x).normals.map(|normal| Carrier::Plane {
        point: Point3::new(x, 0.0, 0.0),
        normal,
    })
}

#[test]
fn a_cylinder_of_the_size_proves_a_round_and_a_plane_of_equal_legs_a_chamfer() {
    let corners = [corner(0.0), corner(50.0)];
    let before = [sides(0.0), sides(50.0)].concat();
    let after = |broken: [Carrier; 2]| [before.clone(), broken.to_vec()].concat();
    assert_eq!(
        proven(
            &corners,
            &before,
            &after([round(0.0, SIZE), round(50.0, SIZE)]),
            SIZE
        ),
        Some(CornerBreak::Round)
    );
    assert_eq!(
        proven(
            &corners,
            &before,
            &after([chamfer(0.0, SIZE), chamfer(50.0, SIZE)]),
            SIZE
        ),
        Some(CornerBreak::Chamfer)
    );
}

#[test]
fn a_corner_that_the_solid_does_not_show_broken_proves_no_shape() {
    let corners = [corner(0.0), corner(50.0)];
    let shape = |before: &[Carrier], after: &[Carrier]| proven(&corners, before, after, SIZE);
    let rounds = [round(0.0, SIZE), round(50.0, SIZE)];
    assert_eq!(shape(&[], &rounds[..1]), None);
    assert_eq!(shape(&[], &[round(0.0, SIZE), round(50.0, 1.5)]), None);
    assert_eq!(shape(&[], &[round(0.0, SIZE), chamfer(50.0, SIZE)]), None);
    assert_eq!(shape(&rounds[..1], &rounds), None);
    assert_eq!(
        shape(&[], &[rounds.to_vec(), vec![chamfer(0.0, SIZE)]].concat()),
        None
    );
    assert_eq!(proven(&[], &[], &rounds, SIZE), None);
}

#[test]
fn a_plane_of_unequal_legs_is_no_chamfer() {
    let normal = Vector3::new(0.6, -0.8, 0.0);
    let plane = Carrier::Plane {
        point: Point3::new(-SIZE, 0.0, 0.0),
        normal,
    };
    assert_eq!(proven(&[corner(0.0)], &[], &[plane], SIZE), None);
}

#[test]
fn a_break_corner_without_its_input_state_is_not_proven() {
    assert!(prove(None, Some(&[]), |_| None).is_err());
}
