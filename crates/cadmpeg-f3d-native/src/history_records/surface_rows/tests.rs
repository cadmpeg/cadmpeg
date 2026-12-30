// SPDX-License-Identifier: Apache-2.0

use super::{Carrier, StateRows};
use crate::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCone, AsmHistoricalCylinder, AsmHistoricalPlane,
    AsmHistoricalTopology,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Sense;

const LINEAR: f64 = 1.0e-6;
const SINE: f64 = 1.0e-9;

fn plane(origin: Point3, normal: Vector3) -> AsmHistoricalPlane {
    AsmHistoricalPlane {
        surface: 1,
        origin,
        normal,
    }
}

fn cylinder(origin: Point3, axis: Vector3, radius: f64) -> AsmHistoricalCylinder {
    AsmHistoricalCylinder {
        surface: 1,
        origin,
        axis,
        radius,
    }
}

fn cone(apex: Point3, axis: Vector3, half_angle: f64) -> AsmHistoricalCone {
    AsmHistoricalCone {
        surface: 1,
        apex,
        axis,
        half_angle,
    }
}

fn same(left: Carrier<'_>, right: Carrier<'_>) -> Option<Sense> {
    left.same_surface(right, LINEAR, SINE)
}

#[test]
fn a_plane_is_one_surface_through_any_of_its_points() {
    let up = Vector3::new(0.0, 0.0, 1.0);
    let down = Vector3::new(0.0, 0.0, -1.0);
    let held = plane(Point3::new(0.0, 0.0, 5.0), up);
    for (other, sense) in [
        (plane(Point3::new(7.0, -3.0, 5.0), up), Some(Sense::Forward)),
        (
            plane(Point3::new(7.0, 0.0, 5.0), down),
            Some(Sense::Reversed),
        ),
        (plane(Point3::new(0.0, 0.0, 5.0 + 1.0e-3), up), None),
        (
            plane(Point3::new(0.0, 0.0, 5.0), Vector3::new(1.0e-3, 0.0, 1.0)),
            None,
        ),
    ] {
        assert_eq!(same(Carrier::Plane(&held), Carrier::Plane(&other)), sense);
    }
}

#[test]
fn a_cylinder_is_one_surface_along_its_axis() {
    let up = Vector3::new(0.0, 0.0, 1.0);
    let held = cylinder(Point3::new(1.0, 2.0, 0.0), up, 4.0);
    for (other, sense) in [
        (
            cylinder(Point3::new(1.0, 2.0, 9.0), up, 4.0),
            Some(Sense::Forward),
        ),
        (cylinder(Point3::new(1.0, 2.0, 9.0), up, 4.001), None),
        (cylinder(Point3::new(1.001, 2.0, 0.0), up, 4.0), None),
    ] {
        assert_eq!(
            same(Carrier::Cylinder(&held), Carrier::Cylinder(&other)),
            sense
        );
    }
    let flat = plane(Point3::new(1.0, 2.0, 0.0), up);
    assert_eq!(same(Carrier::Cylinder(&held), Carrier::Plane(&flat)), None);
}

#[test]
fn a_cone_is_one_surface_only_with_one_apex_and_opening() {
    let up = Vector3::new(0.0, 0.0, 1.0);
    let apex = Point3::new(0.0, 0.0, 3.0);
    let held = cone(apex, up, 0.4);
    for (other, sense) in [
        (cone(apex, up, 0.4), Some(Sense::Forward)),
        (cone(apex, up, 0.41), None),
        (cone(apex, up, 0.4 + 0.5 * LINEAR), None),
        (cone(Point3::new(0.0, 0.0, 3.1), up, 0.4), None),
        (cone(apex, Vector3::new(0.0, 0.0, -1.0), 0.4), None),
    ] {
        assert_eq!(same(Carrier::Cone(&held), Carrier::Cone(&other)), sense);
    }
}

#[test]
fn a_cone_half_angle_uses_the_angular_tolerance() {
    let up = Vector3::new(0.0, 0.0, 1.0);
    let apex = Point3::new(0.0, 0.0, 3.0);
    let held = cone(apex, up, 0.4);
    let other = cone(apex, up, 0.4 + 5.0e-7);
    assert_eq!(
        Carrier::Cone(&held).same_surface(Carrier::Cone(&other), 1.0e-6, 1.0e-9),
        None
    );
    assert_eq!(
        Carrier::Cone(&held).same_surface(Carrier::Cone(&other), 1.0e-6, 4.472_135_953_881_546e-5,),
        Some(Sense::Forward),
    );
}

#[test]
fn a_surface_that_two_rows_state_has_no_carrier() {
    let up = Vector3::new(0.0, 0.0, 1.0);
    let row = plane(Point3::new(0.0, 0.0, 0.0), up);
    let mut topology = AsmHistoricalTopology {
        face_surfaces: vec![AsmHistoricalCarrierBinding {
            entity: 10,
            carrier: 1,
        }]
        .into(),
        surface_planes: vec![row.clone()].into(),
        ..AsmHistoricalTopology::default()
    };
    assert!(StateRows::new(&topology).carrier(10).is_some());
    topology.surface_planes = vec![row.clone(), row].into();
    assert!(StateRows::new(&topology).carrier(10).is_none());
}
