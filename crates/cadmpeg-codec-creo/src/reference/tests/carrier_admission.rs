// SPDX-License-Identifier: Apache-2.0
use crate::reference::{ReferenceCircle, ReferenceCircleCenter};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::scalar::UnitVector3;

fn point(value: [f64; 3]) -> FinitePoint3 {
    FinitePoint3::new(value.into()).expect("finite point")
}
fn radius(value: f64) -> PositiveLength {
    PositiveLength::new(value).expect("positive radius")
}

#[test]
fn reference_circle_constructor_rejects_off_circle_endpoints() {
    assert!(ReferenceCircle::try_new(
        1,
        ReferenceCircleCenter::Stored(point([0.0; 3])),
        radius(1.0),
        UnitVector3::Z_AXIS,
        [point([2.0, 0.0, 0.0]), point([0.0, 2.0, 0.0])],
        0
    )
    .is_none());
}

#[test]
fn reference_circle_diameter_admission_derives_the_endpoint_midpoint() {
    let endpoints = [point([3.0, 2.0, 4.0]), point([-1.0, 2.0, 4.0])];
    let circle = ReferenceCircle::try_new(
        1,
        ReferenceCircleCenter::Diameter,
        radius(2.0),
        UnitVector3::Z_AXIS,
        endpoints,
        0,
    )
    .expect("diameter circle");
    assert_eq!(circle.center(), point([1.0, 2.0, 4.0]));
    assert!(!circle.center_stored());
    assert_eq!([circle.start(), circle.end()], endpoints);
    assert!(ReferenceCircle::try_new(
        1,
        ReferenceCircleCenter::Diameter,
        radius(1.0),
        UnitVector3::Z_AXIS,
        endpoints,
        0
    )
    .is_none());
}
