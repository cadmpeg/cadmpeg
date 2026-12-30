// SPDX-License-Identifier: Apache-2.0
//! Tests: saved line.

use super::extruded_segment_surface;
use super::placed_section_curve_geometry;
use crate::decode::section::SectionGeometry;
use crate::decode::sketch::geometry::saved_profile_chains;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::scalar::Length;
use std::collections::BTreeMap;

#[test]
fn generated_saved_geometry_forms_closed_profiles() {
    let line = |external_id: u32, start: (f64, f64), end: (f64, f64)| {
        (
            external_id,
            SectionGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1))
                .expect("valid test fixture"),
        )
    };
    let geometries = vec![
        line(12, (0.0, 1.0), (1.0, 1.0)),
        (
            10,
            SectionGeometry::Nurbs {
                curve: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
                    None,
                    false,
                )
                .expect("valid test pcurve"),
            },
        ),
        line(13, (0.0, 0.0), (0.0, 1.0)),
        line(11, (1.0, 1.0), (1.0, 0.0)),
        line(20, (5.0, 5.0), (6.0, 5.0)),
        (
            30,
            SectionGeometry::arc(
                Point2::new(8.0, 8.0),
                Length::new(2.0).expect("finite length fixture"),
                Angle::new(0.0).expect("finite angle fixture"),
                Angle::new(std::f64::consts::TAU).expect("finite angle fixture"),
            )
            .expect("valid test fixture"),
        ),
    ];

    let profiles = saved_profile_chains(
        &SketchId::mint("creo:model:sketch#917".to_string()).expect("valid test fixture"),
        &geometries,
    );

    assert_eq!(profiles.len(), 2);
    assert_eq!(
        profiles[0][0].entity.as_str(),
        "creo:featdefs:sketch_entity#917:30"
    );
    assert_eq!(profiles[1].len(), 4);
    assert_eq!(
        profiles[1][0].entity.as_str(),
        "creo:featdefs:sketch_entity#917:10"
    );
    assert!(!profiles[1][0].reversed);
    assert!(profiles[1][1..].iter().all(|entity| entity.reversed));
    assert!(profiles
        .iter()
        .flatten()
        .all(|entity| !entity.entity.as_str().ends_with(":20")));
}

#[test]
fn placed_extrusion_line_defines_plane() {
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
        kind: crate::feature::definitions::FeatureSegmentKind::Line([1, 2]),
        directions: [None; 3],
        center_id: None,
        arc_orientation: None,
        vertical_horizontal: None,
        radius_ref: None,
        radius2_ref: None,
        external_id: 3,
        body: Vec::new(),
        offset: 9,
    };
    let points = BTreeMap::from([(1, [2.0, 3.0]), (2, [6.0, 3.0])]);
    assert_eq!(
        extruded_segment_surface(&transform, &points, &segment),
        Some(SurfaceGeometry::Solved(
            crate::test_support::plane_geometry(
                [10.0, 22.0, 33.0],
                [0.0, 0.0, -1.0],
                [0.0, 1.0, 0.0]
            )
        ))
    );
    assert_eq!(
        placed_section_curve_geometry(&transform, &points, &segment),
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(10.0, 22.0, 33.0),
                Vector3::new(0.0, 1.0, 0.0)
            )
            .expect("valid LineCurve fixture")
        )))
    );
}
