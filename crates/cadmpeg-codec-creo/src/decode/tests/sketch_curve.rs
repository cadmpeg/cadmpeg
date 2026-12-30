// SPDX-License-Identifier: Apache-2.0
//! Tests: sketch curve.

use super::extruded_segment_surface;
use super::placed_section_curve_geometry;
use crate::decode::section::SectionGeometry;
use crate::decode::sweep::surfaces::placed_section_geometry_curve;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Length;
use std::collections::BTreeMap;

#[test]
fn placed_extrusion_arc_defines_cylinder() {
    let transform = crate::placement::FeatureSectionTransform::new(
        5,
        Some(5),
        [10.0, 20.0, 30.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        7,
    )
    .expect("valid section frame");
    let segment = crate::feature::definitions::FeatureSegment {
        construction: false,
        kind: crate::feature::definitions::FeatureSegmentKind::Arc([1, 2]),
        directions: [None; 3],
        center_id: Some(3),
        arc_orientation: Some(0),
        vertical_horizontal: None,
        radius_ref: None,
        radius2_ref: None,
        external_id: 4,
        body: Vec::new(),
        offset: 9,
    };
    let points = BTreeMap::from([(1, [2.0, 0.0]), (2, [-2.0, 0.0]), (3, [0.0, 0.0])]);
    assert_eq!(
        extruded_segment_surface(&transform, &points, &segment),
        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(10.0, 20.0, 30.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                2.0
            )
            .expect("valid CylinderSurface fixture")
        )))
    );
    assert_eq!(
        placed_section_curve_geometry(&transform, &points, &segment),
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(10.0, 20.0, 30.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                2.0
            )
            .expect("valid CircleCurve fixture")
        )))
    );
    assert_eq!(
        placed_section_geometry_curve(
            &transform,
            &SectionGeometry::circle(
                Point2::new(3.0, -4.0),
                Length::new(2.0).expect("finite length fixture")
            )
            .expect("valid test fixture"),
        ),
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(10.0, 23.0, 26.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                2.0
            )
            .expect("valid CircleCurve fixture")
        )))
    );
}
