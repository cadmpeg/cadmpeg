// SPDX-License-Identifier: Apache-2.0
//! Admission of the checked points, directions, frames and placements.

use crate::math::{Point3, Vector3};
use cadmpeg_core::serde_erase::json as json_wire;

#[test]
fn checked_feature_frame_parts_preserve_wire_and_cross_field_refusal() {
    use crate::scalar::UnitVector3;
    use crate::scalar::{
        FinitePoint3, NonzeroVector3, OrthogonalPlaneFrame, PerpendicularUnitPlaneFrame,
        RightHandedUnitCoordinateFrame,
    };

    let origin = Point3::new(1.0, 2.0, 3.0);
    let x = Vector3::new(1.0, 0.0, 0.0);
    let y = Vector3::new(0.0, 1.0, 0.0);
    let z = Vector3::new(0.0, 0.0, 1.0);
    let admitted_origin = FinitePoint3::new(origin).unwrap();
    let plane = PerpendicularUnitPlaneFrame::from_parts(
        admitted_origin,
        UnitVector3::new(x).unwrap(),
        UnitVector3::new(y).unwrap(),
    )
    .unwrap();
    let frame =
        RightHandedUnitCoordinateFrame::from_parts(plane, UnitVector3::new(z).unwrap()).unwrap();
    assert_eq!(
        frame,
        RightHandedUnitCoordinateFrame::new(origin, x, y, z).unwrap()
    );
    assert!(
        RightHandedUnitCoordinateFrame::from_parts(plane, UnitVector3::new(x).unwrap()).is_none()
    );

    let normal = Vector3::new(0.0, 0.0, 2.0);
    let u_axis = Vector3::new(-3.0, 0.0, 0.0);
    let admitted_normal = NonzeroVector3::new(normal).unwrap();
    let admitted_u_axis = NonzeroVector3::new(u_axis).unwrap();
    let datum = OrthogonalPlaneFrame::from_parts(admitted_origin, admitted_normal, admitted_u_axis)
        .unwrap();
    assert_eq!(
        datum,
        OrthogonalPlaneFrame::new(origin, normal, u_axis).unwrap()
    );
    let parallel = NonzeroVector3::new(Vector3::new(0.0, 0.0, 1.0)).unwrap();
    assert!(OrthogonalPlaneFrame::from_parts(admitted_origin, admitted_normal, parallel).is_none());
}

#[test]
fn feature_unit_plane_and_image_bounds_reject_degenerate_geometry() {
    use crate::math::{Point2, Point3, Vector3};
    use crate::scalar::vectors::EPS_FEATURE_UNIT_FRAME;
    use crate::scalar::{NondegenerateImageBounds, PerpendicularUnitPlaneFrame};
    let origin = Point3::new(0.0, 0.0, 0.0);
    let x = Vector3::new(1.0, 0.0, 0.0);
    for other in [
        Vector3::new(0.0, 0.0, 0.0),
        x,
        Vector3::new(f64::INFINITY, 0.0, 0.0),
    ] {
        assert!(PerpendicularUnitPlaneFrame::new(origin, x, other).is_none());
    }
    assert!(PerpendicularUnitPlaneFrame::new(
        origin,
        x,
        Vector3::new(EPS_FEATURE_UNIT_FRAME * 0.5, 1.0, 0.0)
    )
    .is_some());
    assert!(PerpendicularUnitPlaneFrame::new(
        origin,
        x,
        Vector3::new(EPS_FEATURE_UNIT_FRAME * 2.0, 1.0, 0.0)
    )
    .is_none());
    assert!(json_wire::from_value::<PerpendicularUnitPlaneFrame>(
        cadmpeg_core::json!({"origin":origin,"u_axis":x,"v_axis":x})
    )
    .is_err());
    for corners in [
        [Point2::new(2.0, 3.0), Point2::new(-2.0, -3.0)],
        [Point2::new(-2.0, 3.0), Point2::new(2.0, -3.0)],
    ] {
        let bounds = NondegenerateImageBounds::new(corners).unwrap();
        assert_eq!(bounds.corners(), corners);
        assert_eq!(
            bounds.corners(),
            corners.map(|corner| crate::scalar::FinitePoint2::new(corner).unwrap())
        );
        let wire = json_wire::to_value(corners).unwrap();
        assert_eq!(json_wire::to_value(bounds).unwrap(), wire);
        assert_eq!(
            json_wire::from_value::<NondegenerateImageBounds>(wire).unwrap(),
            bounds
        );
    }
    for corners in [
        [Point2::new(0.0, 0.0), Point2::new(0.0, 1.0)],
        [Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
    ] {
        assert!(NondegenerateImageBounds::new(corners).is_none());
        assert!(json_wire::from_value::<NondegenerateImageBounds>(
            json_wire::to_value(corners).unwrap()
        )
        .is_err());
    }
    assert!(
        NondegenerateImageBounds::new([Point2::new(f64::NAN, 0.0), Point2::new(1.0, 1.0)])
            .is_none()
    );
}

#[test]
fn feature_geometry_admission_preserves_nonunit_directions_and_zero_displacements() {
    use crate::scalar::{FinitePoint3, FiniteVector3, NonzeroVector3};
    for point in [Point3::new(0.0, 0.0, 0.0), Point3::new(-1.0, 2.0, f64::MAX)] {
        let admitted = FinitePoint3::new(point).unwrap();
        let wire = json_wire::to_value(point).unwrap();
        assert_eq!(json_wire::to_value(admitted).unwrap(), wire);
        assert_eq!(
            json_wire::from_value::<FinitePoint3>(wire).unwrap(),
            admitted
        );
    }
    for vector in [
        Vector3::new(0.0, 0.0, 0.0),
        Vector3::new(-1.0, 2.0, f64::MAX),
    ] {
        let admitted = FiniteVector3::new(vector).unwrap();
        let wire = json_wire::to_value(vector).unwrap();
        assert_eq!(json_wire::to_value(admitted).unwrap(), wire);
        assert_eq!(
            json_wire::from_value::<FiniteVector3>(wire).unwrap(),
            admitted
        );
    }
    for vector in [Vector3::new(0.0, 0.0, -2.0), Vector3::new(3.0, 4.0, 0.0)] {
        let admitted = NonzeroVector3::new(vector).unwrap();
        let wire = json_wire::to_value(vector).unwrap();
        assert_eq!(json_wire::to_value(admitted).unwrap(), wire);
        assert_eq!(
            json_wire::from_value::<NonzeroVector3>(wire).unwrap(),
            admitted
        );
    }
    for vector in [
        Vector3::new(0.0, 0.0, 0.0),
        Vector3::new(f64::MAX, 0.0, 0.0),
    ] {
        assert!(NonzeroVector3::new(vector).is_none());
        assert!(
            json_wire::from_value::<NonzeroVector3>(json_wire::to_value(vector).unwrap()).is_err()
        );
    }
    for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for axis in 0..3 {
            let mut components = [0.0; 3];
            components[axis] = invalid;
            assert!(FinitePoint3::new(Point3::from(components)).is_none());
            assert!(FiniteVector3::new(Vector3::from(components)).is_none());
            assert!(NonzeroVector3::new(Vector3::from(components)).is_none());
            let deserialize_point = || {
                serde::de::value::MapDeserializer::<_, serde::de::value::Error>::new(
                    [
                        ("x", components[0]),
                        ("y", components[1]),
                        ("z", components[2]),
                    ]
                    .into_iter(),
                )
            };
            assert!(
                <FinitePoint3 as serde::Deserialize>::deserialize(deserialize_point()).is_err()
            );
            assert!(
                <FiniteVector3 as serde::Deserialize>::deserialize(deserialize_point()).is_err()
            );
            assert!(
                <NonzeroVector3 as serde::Deserialize>::deserialize(deserialize_point()).is_err()
            );
        }
    }
}

#[test]
fn plane_frame_admission_rejects_nonfinite_degenerate_and_nonorthogonal_directions() {
    use crate::scalar::OrthogonalPlaneFrame;
    let origin = Point3::new(0.0, 0.0, 0.0);
    let normal = Vector3::new(0.0, 0.0, 2.0);
    for u_axis in [Vector3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 1.0)] {
        assert!(OrthogonalPlaneFrame::new(origin, normal, u_axis).is_none());
        let wire = cadmpeg_core::json!({"origin":origin,"normal":normal,"u_axis":u_axis});
        assert!(json_wire::from_value::<OrthogonalPlaneFrame>(wire).is_err());
    }
    let u_axis = Vector3::new(3.0, 0.0, 0.0);
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(OrthogonalPlaneFrame::new(Point3::new(value, 0.0, 0.0), normal, u_axis).is_none());
        assert!(OrthogonalPlaneFrame::new(origin, Vector3::new(0.0, 0.0, value), u_axis).is_none());
    }
    let small = f64::EPSILON / 2.0;
    assert!(OrthogonalPlaneFrame::new(origin, Vector3::new(0.0, 0.0, small), u_axis).is_some());
    assert!(OrthogonalPlaneFrame::new(origin, normal, Vector3::new(small, 0.0, 0.0)).is_some());
}

#[test]
fn plane_frame_uses_sequential_relative_tolerance() {
    use crate::scalar::vectors::EPS_FEATURE_PLANE_ORTHOGONAL;
    use crate::scalar::OrthogonalPlaneFrame;
    let origin = Point3::new(0.0, 0.0, 0.0);
    let normal = Vector3::new(0.0, 0.0, 0.1);
    let u_axis = Vector3::new(0.7, 0.0, EPS_FEATURE_PLANE_ORTHOGONAL * 0.7);
    let dot = normal.dot(u_axis).abs();
    let datum_bound = EPS_FEATURE_PLANE_ORTHOGONAL * (normal.norm() * u_axis.norm());
    let support_bound = (EPS_FEATURE_PLANE_ORTHOGONAL * normal.norm()) * u_axis.norm();
    assert!(dot > datum_bound);
    assert!(dot <= support_bound);
    assert!(OrthogonalPlaneFrame::new(origin, normal, u_axis).is_some());
}
