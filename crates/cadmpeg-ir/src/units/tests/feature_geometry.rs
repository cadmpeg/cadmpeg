// SPDX-License-Identifier: Apache-2.0
//! Admission of the checked points, directions, frames and placements.

use crate::math::{Point3, Vector3};
use cadmpeg_core::serde_erase::json as json_wire;

#[test]
fn block_placement_admission_requires_a_right_handed_rigid_transform() {
    use crate::transform::Transform;
    use crate::units::ProperRigidTransform;
    for rows in [
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
        [
            [0.0, -1.0, 0.0, 3.0],
            [1.0, 0.0, 0.0, -2.0],
            [0.0, 0.0, 1.0, 5.0],
        ],
    ] {
        let transform = Transform::affine(rows).unwrap();
        let placement = ProperRigidTransform::new(transform).unwrap();
        let wire = json_wire::to_value(transform).unwrap();
        assert_eq!(json_wire::to_value(placement).unwrap(), wire);
        assert_eq!(
            json_wire::from_value::<ProperRigidTransform>(wire).unwrap(),
            placement
        );
    }
    for rows in [
        [
            [2.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
        [
            [1.0, 0.25, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
        [
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
    ] {
        let transform = Transform::affine(rows).unwrap();
        assert!(ProperRigidTransform::new(transform).is_none());
        assert!(json_wire::from_value::<ProperRigidTransform>(
            json_wire::to_value(transform).unwrap()
        )
        .is_err());
    }
}

#[test]
fn checked_feature_frame_parts_preserve_wire_and_cross_field_refusal() {
    use crate::units::UnitVector3;
    use crate::units::{
        FiniteNonzeroSquaredNormVector3, FinitePoint3, PerpendicularUnitPlaneFrame,
        ProductScaledOrthogonalPlaneFrame, RightHandedUnitCoordinateFrame,
        SequentiallyScaledOrthogonalPlaneFrame,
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
    let admitted_normal = FiniteNonzeroSquaredNormVector3::new(normal).unwrap();
    let admitted_u_axis = FiniteNonzeroSquaredNormVector3::new(u_axis).unwrap();
    let datum = ProductScaledOrthogonalPlaneFrame::from_parts(
        admitted_origin,
        admitted_normal,
        admitted_u_axis,
    )
    .unwrap();
    let support = SequentiallyScaledOrthogonalPlaneFrame::from_parts(
        admitted_origin,
        admitted_normal,
        admitted_u_axis,
    )
    .unwrap();
    assert_eq!(
        datum,
        ProductScaledOrthogonalPlaneFrame::new(origin, normal, u_axis).unwrap()
    );
    assert_eq!(
        support,
        SequentiallyScaledOrthogonalPlaneFrame::new(origin, normal, u_axis).unwrap()
    );
    let parallel = FiniteNonzeroSquaredNormVector3::new(Vector3::new(0.0, 0.0, 1.0)).unwrap();
    assert!(ProductScaledOrthogonalPlaneFrame::from_parts(
        admitted_origin,
        admitted_normal,
        parallel
    )
    .is_none());
    assert!(SequentiallyScaledOrthogonalPlaneFrame::from_parts(
        admitted_origin,
        admitted_normal,
        parallel
    )
    .is_none());
}

#[test]
fn feature_unit_plane_and_image_bounds_reject_degenerate_geometry() {
    use crate::math::{Point2, Point3, Vector3};
    use crate::units::EPS_FEATURE_UNIT_FRAME;
    use crate::units::{NondegenerateImageBounds, PerpendicularUnitPlaneFrame};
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
            corners.map(|corner| crate::units::FinitePoint2::new(corner).unwrap())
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
    use crate::units::{FiniteNonzeroSquaredNormVector3, FinitePoint3, FiniteVector3};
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
        let admitted = FiniteNonzeroSquaredNormVector3::new(vector).unwrap();
        let wire = json_wire::to_value(vector).unwrap();
        assert_eq!(json_wire::to_value(admitted).unwrap(), wire);
        assert_eq!(
            json_wire::from_value::<FiniteNonzeroSquaredNormVector3>(wire).unwrap(),
            admitted
        );
    }
    for vector in [
        Vector3::new(0.0, 0.0, 0.0),
        Vector3::new(f64::MAX, 0.0, 0.0),
    ] {
        assert!(FiniteNonzeroSquaredNormVector3::new(vector).is_none());
        assert!(json_wire::from_value::<FiniteNonzeroSquaredNormVector3>(
            json_wire::to_value(vector).unwrap()
        )
        .is_err());
    }
    for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for axis in 0..3 {
            let mut components = [0.0; 3];
            components[axis] = invalid;
            assert!(FinitePoint3::new(Point3::from(components)).is_none());
            assert!(FiniteVector3::new(Vector3::from(components)).is_none());
            assert!(FiniteNonzeroSquaredNormVector3::new(Vector3::from(components)).is_none());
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
                <FiniteNonzeroSquaredNormVector3 as serde::Deserialize>::deserialize(
                    deserialize_point()
                )
                .is_err()
            );
        }
    }
}

#[test]
fn a_point_from_finite_coordinates_holds_them_bit_for_bit() {
    use crate::scalar::FiniteReal;
    use crate::units::FinitePoint3;
    for [x, y, z] in [[0.0, -0.0, 1.0], [f64::MAX, f64::MIN, 5.0e-324]] {
        let point = FinitePoint3::from_coordinates(
            FiniteReal::new(x).unwrap(),
            FiniteReal::new(y).unwrap(),
            FiniteReal::new(z).unwrap(),
        );
        assert_eq!(
            [point.x, point.y, point.z].map(f64::to_bits),
            [x, y, z].map(f64::to_bits)
        );
        assert_eq!(point, FinitePoint3::new(Point3::new(x, y, z)).unwrap());
    }
}

#[test]
fn plane_frame_admission_rejects_nonfinite_degenerate_and_nonorthogonal_directions() {
    use crate::units::{ProductScaledOrthogonalPlaneFrame, SequentiallyScaledOrthogonalPlaneFrame};
    let origin = Point3::new(0.0, 0.0, 0.0);
    let normal = Vector3::new(0.0, 0.0, 2.0);
    for u_axis in [Vector3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 1.0)] {
        assert!(ProductScaledOrthogonalPlaneFrame::new(origin, normal, u_axis).is_none());
        assert!(SequentiallyScaledOrthogonalPlaneFrame::new(origin, normal, u_axis).is_none());
        let wire = cadmpeg_core::json!({"origin":origin,"normal":normal,"u_axis":u_axis});
        assert!(json_wire::from_value::<ProductScaledOrthogonalPlaneFrame>(wire.clone()).is_err());
        assert!(json_wire::from_value::<SequentiallyScaledOrthogonalPlaneFrame>(wire).is_err());
    }
    let u_axis = Vector3::new(3.0, 0.0, 0.0);
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(ProductScaledOrthogonalPlaneFrame::new(
            Point3::new(value, 0.0, 0.0),
            normal,
            u_axis
        )
        .is_none());
        assert!(SequentiallyScaledOrthogonalPlaneFrame::new(
            origin,
            Vector3::new(0.0, 0.0, value),
            u_axis
        )
        .is_none());
    }
    let small = f64::EPSILON / 2.0;
    assert!(
        ProductScaledOrthogonalPlaneFrame::new(origin, Vector3::new(0.0, 0.0, small), u_axis)
            .is_some()
    );
    assert!(SequentiallyScaledOrthogonalPlaneFrame::new(
        origin,
        normal,
        Vector3::new(small, 0.0, 0.0)
    )
    .is_some());
}

#[test]
fn plane_frame_owners_preserve_their_distinct_floating_point_thresholds() {
    use crate::units::EPS_FEATURE_PLANE_ORTHOGONAL;
    use crate::units::{ProductScaledOrthogonalPlaneFrame, SequentiallyScaledOrthogonalPlaneFrame};
    let origin = Point3::new(0.0, 0.0, 0.0);
    let normal = Vector3::new(0.0, 0.0, 0.1);
    let u_axis = Vector3::new(0.7, 0.0, EPS_FEATURE_PLANE_ORTHOGONAL * 0.7);
    let dot = normal.dot(u_axis).abs();
    let datum_bound = EPS_FEATURE_PLANE_ORTHOGONAL * (normal.norm() * u_axis.norm());
    let support_bound = (EPS_FEATURE_PLANE_ORTHOGONAL * normal.norm()) * u_axis.norm();
    assert!(dot > datum_bound);
    assert!(dot <= support_bound);
    assert!(ProductScaledOrthogonalPlaneFrame::new(origin, normal, u_axis).is_none());
    assert!(SequentiallyScaledOrthogonalPlaneFrame::new(origin, normal, u_axis).is_some());
}

#[test]
fn feature_direction_from_unit_vector_keeps_the_admitted_components() {
    use crate::units::FiniteNonzeroSquaredNormVector3;
    use crate::units::{OrthonormalFrame3, UnitVector3};

    for vector in [
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(0.6, -0.8, 0.0),
        Vector3::new(1.0 + 0.5e-9, 0.0, 0.0),
        Vector3::new(0.0, -(1.0 - 0.5e-9), 0.0),
    ] {
        let unit = UnitVector3::new(vector).unwrap();
        for (unit, expected) in [
            (unit, vector),
            (
                unit.reversed(),
                Vector3::new(-vector.x, -vector.y, -vector.z),
            ),
        ] {
            let direction = FiniteNonzeroSquaredNormVector3::from(unit);
            assert_eq!(
                [direction.x, direction.y, direction.z].map(f64::to_bits),
                [expected.x, expected.y, expected.z].map(f64::to_bits)
            );
            assert_eq!(
                FiniteNonzeroSquaredNormVector3::new(expected),
                Some(direction)
            );
        }
    }
    let frame =
        OrthonormalFrame3::new(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0)).unwrap();
    assert_eq!(
        FiniteNonzeroSquaredNormVector3::from(*frame.axis()).get(),
        *frame.axis().as_raw()
    );
    assert_eq!(
        FiniteNonzeroSquaredNormVector3::from(*frame.reference()).get(),
        *frame.reference().as_raw()
    );
}

#[test]
fn feature_direction_reversed_negates_the_components_and_stays_admitted() {
    use crate::units::FiniteNonzeroSquaredNormVector3;

    for vector in [
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(0.6, -0.8, 0.0),
        Vector3::new(-0.0, 3.0, -4.0),
        Vector3::new(1.0e154, 0.0, -0.0),
        Vector3::new(1.0e-160, 0.0, 0.0),
        Vector3::new(-2.5, 1.0e-300, 7.0e100),
    ] {
        let direction = FiniteNonzeroSquaredNormVector3::new(vector).unwrap();
        let reversed = direction.reversed();
        assert_eq!(
            [reversed.x, reversed.y, reversed.z].map(f64::to_bits),
            [-vector.x, -vector.y, -vector.z].map(f64::to_bits)
        );
        assert_eq!(
            FiniteNonzeroSquaredNormVector3::new(reversed.get()),
            Some(reversed)
        );
        assert_eq!(
            reversed.dot(reversed.get()).to_bits(),
            direction.dot(direction.get()).to_bits()
        );
        let restored = reversed.reversed();
        assert_eq!(
            [restored.x, restored.y, restored.z].map(f64::to_bits),
            [vector.x, vector.y, vector.z].map(f64::to_bits)
        );
    }
}

#[test]
fn finite_point_negated_negates_the_coordinates_and_stays_admitted() {
    use crate::units::FinitePoint3;

    for point in [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(-0.0, 1.0, -2.5),
        Point3::new(f64::MAX, -f64::MAX, f64::MIN_POSITIVE),
        Point3::new(5.0e-324, -1.0e300, 3.0),
    ] {
        let admitted = FinitePoint3::new(point).unwrap();
        let negated = admitted.negated();
        assert_eq!(
            [negated.x, negated.y, negated.z].map(f64::to_bits),
            [-point.x, -point.y, -point.z].map(f64::to_bits)
        );
        assert_eq!(FinitePoint3::new(negated.get()), Some(negated));
        let restored = negated.negated();
        assert_eq!(
            [restored.x, restored.y, restored.z].map(f64::to_bits),
            [point.x, point.y, point.z].map(f64::to_bits)
        );
    }
}

#[test]
fn feature_frames_replace_the_origin_and_keep_the_admitted_axes() {
    use crate::units::{
        FinitePoint3, PerpendicularUnitPlaneFrame, ProductScaledOrthogonalPlaneFrame,
        RightHandedUnitCoordinateFrame, SequentiallyScaledOrthogonalPlaneFrame,
    };

    let origin = Point3::new(1.0, 2.0, 3.0);
    let moved = Point3::new(-4.0, 5.0e-324, f64::MAX);
    let moved_origin = FinitePoint3::new(moved).unwrap();
    let x = Vector3::new(0.6, 0.8, 0.0);
    let y = Vector3::new(-0.8, 0.6, 0.0);
    let z = Vector3::new(0.0, 0.0, 1.0);

    let unit = PerpendicularUnitPlaneFrame::new(origin, x, y).unwrap();
    assert_eq!(
        unit.with_origin(moved_origin),
        PerpendicularUnitPlaneFrame::new(moved, x, y).unwrap()
    );
    let coordinate = RightHandedUnitCoordinateFrame::new(origin, x, y, z).unwrap();
    assert_eq!(
        coordinate.with_origin(moved_origin),
        RightHandedUnitCoordinateFrame::new(moved, x, y, z).unwrap()
    );

    // The plane frames keep non-unit directions with their magnitudes.
    let normal = Vector3::new(0.0, 0.0, 2.0);
    let u_axis = Vector3::new(3.0, 0.0, 0.0);
    let datum = ProductScaledOrthogonalPlaneFrame::new(origin, normal, u_axis).unwrap();
    let moved_datum = datum.with_origin(moved_origin);
    assert_eq!(
        moved_datum,
        ProductScaledOrthogonalPlaneFrame::new(moved, normal, u_axis).unwrap()
    );
    assert_eq!(moved_datum.normal(), normal);
    assert_eq!(moved_datum.u_axis(), u_axis);
    let support = SequentiallyScaledOrthogonalPlaneFrame::new(origin, normal, u_axis).unwrap();
    assert_eq!(
        support.with_origin(moved_origin),
        SequentiallyScaledOrthogonalPlaneFrame::new(moved, normal, u_axis).unwrap()
    );
    assert_eq!(
        [
            moved_datum.origin().x,
            moved_datum.origin().y,
            moved_datum.origin().z
        ]
        .map(f64::to_bits),
        [moved.x, moved.y, moved.z].map(f64::to_bits)
    );
}

#[test]
fn with_translation_keeps_the_linear_rows_and_the_rigid_admission() {
    use crate::transform::Transform;
    use crate::units::{FiniteVector3, ProperRigidTransform};

    let (sine, cosine) = 0.6_f64.sin_cos();
    let transform = Transform::affine([
        [cosine, -sine, 0.0, 4.0],
        [sine, cosine, 0.0, -2.0],
        [0.0, 0.0, 1.0, 1.0],
    ])
    .unwrap();
    let translation = FiniteVector3::new(Vector3::new(-0.0, 5.0e-324, f64::MAX)).unwrap();
    let moved = transform.with_translation(translation);
    let mut expected = transform.affine_rows();
    for (row, component) in expected.iter_mut().zip([-0.0, 5.0e-324, f64::MAX]) {
        row[3] = component;
    }
    assert_eq!(
        moved.affine_rows().map(|row| row.map(f64::to_bits)),
        expected.map(|row| row.map(f64::to_bits))
    );
    assert_eq!(Transform::affine(expected), Some(moved));

    let placement = ProperRigidTransform::new(transform).unwrap();
    let placed = placement.with_translation(translation);
    assert_eq!(ProperRigidTransform::new(moved), Some(placed));
}

#[test]
fn apply_point_hands_back_an_admitted_point_bit_for_bit() {
    use crate::transform::Transform;
    use crate::units::FinitePoint3;

    let transform = Transform::affine([
        [2.0, 0.5, 0.0, 4.0],
        [0.0, 3.0, 0.0, -2.0],
        [0.0, 0.0, 4.0, 1.0],
    ])
    .unwrap();
    for point in [
        Point3::new(1.0, 2.0, 3.0),
        Point3::new(-0.0, 5.0e-324, -1.0e300),
    ] {
        let admitted = FinitePoint3::new(point).unwrap();
        let placed = transform.apply_point(admitted.get()).unwrap();
        let raw = transform.apply_point(point).unwrap().get();
        assert_eq!(
            [placed.x, placed.y, placed.z].map(f64::to_bits),
            [raw.x, raw.y, raw.z].map(f64::to_bits)
        );
        assert_eq!(FinitePoint3::new(raw), Some(placed));
    }

    // A finite translation added to a coordinate near the finite range
    // overflows, and the transform hands back no point.
    let overflow = Transform::affine([
        [1.0, 0.0, 0.0, f64::MAX],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    let edge = FinitePoint3::new(Point3::new(f64::MAX, 0.0, 0.0)).unwrap();
    assert_eq!(overflow.apply_point(edge.get()), None);
    assert_eq!(
        overflow.apply_point(FinitePoint3::new(Point3::new(0.0, 0.0, 1.0)).unwrap().get()),
        FinitePoint3::new(Point3::new(f64::MAX, 0.0, 1.0))
    );
}

#[test]
fn apply_vector_hands_back_an_admitted_vector_bit_for_bit() {
    use crate::transform::Transform;
    use crate::units::FiniteVector3;

    let transform = Transform::affine([
        [2.0, 0.5, 0.0, 4.0],
        [0.0, 3.0, 0.0, -2.0],
        [0.0, 0.0, 4.0, 1.0],
    ])
    .unwrap();
    for vector in [
        Vector3::new(1.0, 2.0, 3.0),
        Vector3::new(-0.0, 5.0e-324, -1.0e300),
    ] {
        let admitted = FiniteVector3::new(vector).unwrap();
        let placed = transform.apply_vector(admitted.get()).unwrap();
        let raw = transform.apply_vector(vector).unwrap().get();
        assert_eq!(
            [placed.x, placed.y, placed.z].map(f64::to_bits),
            [raw.x, raw.y, raw.z].map(f64::to_bits)
        );
        assert_eq!(FiniteVector3::new(raw), Some(placed));
    }

    // The translation does not act on a vector; a scale overflows it.
    let stretch = Transform::affine([
        [f64::MAX, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    let unit = FiniteVector3::new(Vector3::new(1.0, 0.0, 0.0)).unwrap();
    assert_eq!(
        stretch.apply_vector(unit.get()),
        FiniteVector3::new(Vector3::new(f64::MAX, 0.0, 0.0))
    );
    assert_eq!(
        stretch.apply_vector(stretch.apply_vector(unit.get()).unwrap().get()),
        None
    );
}

#[test]
fn feature_geometry_constants_are_the_admitted_literals() {
    use crate::units::{FiniteNonzeroSquaredNormVector3, FinitePoint3};

    let origin = Point3::new(0.0, 0.0, 0.0);
    assert_eq!(FinitePoint3::new(origin), Some(FinitePoint3::ZERO));
    assert_eq!(
        [
            FinitePoint3::ZERO.x,
            FinitePoint3::ZERO.y,
            FinitePoint3::ZERO.z
        ]
        .map(f64::to_bits),
        [origin.x, origin.y, origin.z].map(f64::to_bits)
    );
    let z_axis = Vector3::new(0.0, 0.0, 1.0);
    assert_eq!(
        FiniteNonzeroSquaredNormVector3::new(z_axis),
        Some(FiniteNonzeroSquaredNormVector3::Z_AXIS)
    );
    assert_eq!(
        [
            FiniteNonzeroSquaredNormVector3::Z_AXIS.x,
            FiniteNonzeroSquaredNormVector3::Z_AXIS.y,
            FiniteNonzeroSquaredNormVector3::Z_AXIS.z
        ]
        .map(f64::to_bits),
        [z_axis.x, z_axis.y, z_axis.z].map(f64::to_bits)
    );
}

#[test]
fn feature_frames_hold_their_admitted_unit_axes() {
    use crate::units::UnitVector3;
    use crate::units::{
        FiniteNonzeroSquaredNormVector3, FiniteVector3, PerpendicularUnitPlaneFrame,
        RightHandedUnitCoordinateFrame,
    };

    let origin = Point3::new(1.0, 2.0, 3.0);
    let u = Vector3::new(0.0, 1.0, 0.0);
    let v = Vector3::new(0.0, 0.0, 1.0);
    let plane = PerpendicularUnitPlaneFrame::new(origin, u, v).unwrap();
    assert_eq!(plane.u_axis(), UnitVector3::new(u).unwrap());
    assert_eq!(plane.v_axis(), UnitVector3::new(v).unwrap());
    assert_eq!(
        json_wire::to_value(plane).unwrap(),
        cadmpeg_core::json!({"origin": origin, "u_axis": u, "v_axis": v})
    );
    let frame = RightHandedUnitCoordinateFrame::new(
        origin,
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    )
    .unwrap();
    assert_eq!(
        [frame.x_axis(), frame.y_axis(), frame.z_axis()],
        [
            UnitVector3::X_AXIS,
            UnitVector3::Y_AXIS,
            UnitVector3::Z_AXIS
        ]
    );
    let direction = FiniteNonzeroSquaredNormVector3::new(Vector3::new(0.0, 3.0, 4.0)).unwrap();
    assert_eq!(
        FiniteVector3::from(direction),
        FiniteVector3::new(Vector3::new(0.0, 3.0, 4.0)).unwrap()
    );
}
