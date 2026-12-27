// SPDX-License-Identifier: Apache-2.0
//! Admission of placements, and the admitted parts that a transform gives.

use super::Transform;
use crate::math::{Point3, Vector3};
use cadmpeg_core::serde_erase::json as json_wire;

#[test]
fn block_placement_admission_requires_a_right_handed_rigid_transform() {
    use crate::transform::ProperRigidTransform;
    use crate::transform::Transform;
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
fn apply_point_hands_back_an_admitted_point_bit_for_bit() {
    use crate::scalar::FinitePoint3;
    use crate::transform::Transform;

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
    use crate::scalar::FiniteVector3;
    use crate::transform::Transform;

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
fn proper_rigid_transform_projects_checked_frame_columns() {
    use crate::transform::Transform;

    let rotation = Transform::affine([
        [0.0, -1.0, 0.0, 2.0],
        [1.0, 0.0, 0.0, 3.0],
        [0.0, 0.0, 1.0, 4.0],
    ])
    .unwrap();
    let frame = rotation
        .proper_rigid_frame()
        .expect("proper rigid transform");
    assert_eq!(*frame.axis().as_raw(), Vector3::new(0.0, 0.0, 1.0));
    assert_eq!(*frame.reference().as_raw(), Vector3::new(0.0, 1.0, 0.0));
    let shear = Transform::affine([
        [1.0, 0.25, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    assert!(shear.proper_rigid_frame().is_none());
}
