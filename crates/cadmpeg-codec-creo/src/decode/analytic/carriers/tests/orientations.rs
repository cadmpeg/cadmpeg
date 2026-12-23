// SPDX-License-Identifier: Apache-2.0

use super::super::native_face_orientations;
use crate::test_support::feature_row;

#[test]
fn native_face_orientation_indexes_preserve_service_values() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.push(crate::surface::SurfaceRow {
        reversed: true,
        ..crate::test_support::surface_row(17, crate::surface::SurfaceKind::Plane, 1, 0)
    });
    scan.features.rows.push(feature_row(
        23,
        Some(crate::feature::schema::SchemaClass::Round),
    ));
    let orientations = native_face_orientations(&scan);
    assert_eq!(orientations.get(&17), Some(&true));
}
