// SPDX-License-Identifier: Apache-2.0
use super::*;

use cadmpeg_ir::math::Point3;

use crate::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalFaceSense, AsmHistoricalPlane,
};

const EPS_START_OFFSET_ANGULAR: f64 = 1.0e-9;
const EPS_START_OFFSET_LENGTH: f64 = 1.0e-12;

fn length(value: f64) -> Length {
    Length::new(value).expect("finite length")
}

fn plane_face(forward: bool) -> AsmHistoricalTopology {
    AsmHistoricalTopology {
        faces: vec![7],
        surfaces: vec![70],
        face_surfaces: vec![AsmHistoricalCarrierBinding {
            entity: 7,
            carrier: 70,
        }]
        .into(),
        surface_planes: vec![AsmHistoricalPlane {
            surface: 70,
            origin: Point3::new(0.0, 0.0, 3.0),
            normal: Vector3::new(0.0, 0.0, 1.0),
        }]
        .into(),
        face_senses: vec![AsmHistoricalFaceSense { face: 7, forward }].into(),
        ..AsmHistoricalTopology::default()
    }
}

#[test]
fn a_start_offset_keeps_its_sign_when_the_outward_normal_runs_with_the_travel() {
    let travel = Vector3::new(0.0, 0.0, 1.0);
    let along = along_travel(length(-5.0), travel, travel, EPS_START_OFFSET_ANGULAR);
    assert_eq!(along, Some(length(-5.0)));
}

#[test]
fn a_start_offset_changes_sign_when_the_outward_normal_runs_against_the_travel() {
    let along = along_travel(
        length(-5.0),
        Vector3::new(0.0, 0.0, -1.0),
        Vector3::new(0.0, 0.0, 2.0),
        EPS_START_OFFSET_ANGULAR,
    );
    assert_eq!(along, Some(length(5.0)));
}

#[test]
fn an_inclined_start_face_offset_divides_by_the_normal_travel_cosine_as_an_assumption() {
    let along = along_travel(
        length(0.5),
        Vector3::new(-1.0, 0.0, 1.0),
        Vector3::new(0.0, 0.0, 1.0),
        EPS_START_OFFSET_ANGULAR,
    )
    .expect("an inclined face has a travel reading");
    assert!((along.get() - 0.5 * std::f64::consts::SQRT_2).abs() < EPS_START_OFFSET_LENGTH);
}

#[test]
fn a_start_offset_has_no_travel_reading_when_the_outward_normal_is_perpendicular() {
    let along = along_travel(
        length(-5.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        EPS_START_OFFSET_ANGULAR,
    );
    assert_eq!(along, None);
}

#[test]
fn a_historical_face_points_outward_by_its_sense() {
    assert_eq!(
        historical_outward(&plane_face(true), 7),
        Some(Vector3::new(0.0, 0.0, 1.0))
    );
    assert_eq!(
        historical_outward(&plane_face(false), 7),
        Some(Vector3::new(0.0, 0.0, -1.0))
    );
    let mut unsensed = plane_face(true);
    unsensed.face_senses.clear();
    assert_eq!(historical_outward(&unsensed, 7), None);
}
