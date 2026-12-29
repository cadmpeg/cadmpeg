// SPDX-License-Identifier: Apache-2.0

use crate::math::Point3;
use crate::scalar::FinitePoint3;
use crate::subd::{SubdVertex, SubdVertexTag};
use cadmpeg_core::serde_erase::json;

#[test]
fn vertex_admission_and_point_edits_require_finite_coordinates() {
    let mut vertex =
        SubdVertex::new(Point3::new(-1.0, 2.0, 3.0), SubdVertexTag::Smooth, None).unwrap();
    let original = vertex.clone();
    for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for point in [
            Point3::new(invalid, 0.0, 0.0),
            Point3::new(0.0, invalid, 0.0),
            Point3::new(0.0, 0.0, invalid),
        ] {
            assert!(SubdVertex::new(point, SubdVertexTag::Smooth, None).is_err());
            assert!(FinitePoint3::new(point).is_none());
            assert_eq!(vertex, original);
        }
    }
    let point = Point3::new(f64::MAX, -f64::MAX, 0.0);
    vertex.set_point(FinitePoint3::new(point).unwrap());
    assert_eq!(vertex.point(), point);
    let wire = json::to_value(&vertex).unwrap();
    assert_eq!(wire, cadmpeg_core::json!({"point": point, "tag": "smooth"}));
    assert_eq!(json::from_value::<SubdVertex>(wire).unwrap(), vertex);
}
