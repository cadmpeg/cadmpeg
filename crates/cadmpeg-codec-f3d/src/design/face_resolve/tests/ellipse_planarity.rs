// SPDX-License-Identifier: Apache-2.0
use crate::design::face_resolve::sketch_curve_is_spatial;
use crate::records::references::DesignClassTag;
use crate::records::sketch_geometry::{SketchCurveGeometry, SketchCurveIdentity};
use cadmpeg_ir::math::{Point3, Vector3};

const LINEAR_TOLERANCE: f64 = 1.0e-6;

fn ellipse(center: Point3, major: Vector3, minor: Vector3) -> SketchCurveIdentity {
    SketchCurveIdentity {
        id: "Design/BulkStream.dat:sketch-curve#7".to_owned(),
        record_index: 7,
        owner_reference: Some(100),
        geometry_group: None,
        class_tag: DesignClassTag::try_from("300".to_owned()).unwrap(),
        byte_offset: 0,
        geometry_offset: 0,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(7).unwrap(),
        secondary_id: 0,
        geometry: Some(
            SketchCurveGeometry::ellipse(center, [major, minor], [20.0, 10.0], [0.0, 1.0]).unwrap(),
        ),
        planar_z_noise: None,
        tail_marker: None,
        construction: None,
        fixed: None,
    }
}

#[test]
fn an_ellipse_in_the_sketch_plane_is_planar() {
    let curve = ellipse(
        Point3::new(1.0, 2.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, -1.0, 0.0),
    );
    assert!(!sketch_curve_is_spatial(&curve, LINEAR_TOLERANCE));
}

#[test]
fn an_ellipse_off_the_sketch_plane_is_spatial() {
    let raised = ellipse(
        Point3::new(1.0, 2.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    );
    let tilted = ellipse(
        Point3::new(1.0, 2.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    );
    assert!(sketch_curve_is_spatial(&raised, LINEAR_TOLERANCE));
    assert!(sketch_curve_is_spatial(&tilted, LINEAR_TOLERANCE));
}

#[test]
fn an_ellipse_whose_axes_leave_no_sketch_normal_is_spatial() {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let curve = ellipse(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(half, half, -1.0e-9),
        Vector3::new(-half, half, 1.0e-9),
    );
    assert!(sketch_curve_is_spatial(&curve, LINEAR_TOLERANCE));
}
