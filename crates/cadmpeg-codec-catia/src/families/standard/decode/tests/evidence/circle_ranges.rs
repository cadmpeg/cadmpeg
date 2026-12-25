// SPDX-License-Identifier: Apache-2.0

use super::super::edge_curve;
use crate::families::standard::decode::edge_geometry::native_support_circle_param_range;
use crate::families::standard::decode::tests::checked_circle;
use crate::families::standard::decode::StandardEdgeSupport;
use crate::families::standard::records::StandardCurveSupport;
use crate::test_support::test_geometry::{cylinder_surface, line_pcurve};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::PointId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::Point;
use cadmpeg_ir::AnnotationBuilder;
use std::collections::HashMap;

#[test]
fn native_support_pcurve_midpoint_selects_an_unwitnessed_circle_branch() {
    let cylinder = cylinder_surface(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
    );
    let pcurve = line_pcurve(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0));
    let native = StandardEdgeSupport {
        surface_object_ids: [20, 21],
        carriers: [
            crate::families::b5::transfer::ResolvedPcurveSurface::Geometry(cylinder.clone()),
            crate::families::b5::transfer::ResolvedPcurveSurface::Geometry(cylinder),
        ],
        charts: <[_; 2]>::default(),
        pcurves: [pcurve.clone(), pcurve],
        parameter_range: [0.0, 1.5 * std::f64::consts::PI],
    };
    let start = Point3::new(1.0, 0.0, 0.0);
    let end = Point3::new(0.0, -1.0, 0.0);
    assert_eq!(
        native_support_circle_param_range(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &native,
            Point3::new(0.0, 0.0, 0.0),
            1.0,
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            [start, end]
        )
        .expect("evaluator allocation succeeds"),
        Some([0.0, 1.5 * std::f64::consts::PI])
    );
    let mut disagreeing = native.clone();
    disagreeing.pcurves[1] = line_pcurve(Point2::new(0.0, 1.0), Point2::new(1.0, 0.0));
    assert!(native_support_circle_param_range(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &disagreeing,
        Point3::new(0.0, 0.0, 0.0),
        1.0,
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        [start, end]
    )
    .expect("evaluator allocation succeeds")
    .is_none());
    assert!(native_support_circle_param_range(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &native,
        Point3::new(0.0, 0.0, 0.0),
        1.0,
        Vector3::new(0.0, 0.0, -1.0),
        Vector3::new(1.0, 0.0, 0.0),
        [start, end]
    )
    .expect("evaluator allocation succeeds")
    .is_none());

    let mut ir = CadIr::empty();
    for (index, position) in [start, end].into_iter().enumerate() {
        ir.geometry.points.push(Point::new(
            PointId::mint(format!("catia:test:point#p{index}")).expect("identity grammar"),
            cadmpeg_ir::units::FinitePoint3::new(position).expect("a finite position is a point"),
            None,
        ));
    }
    let support = StandardCurveSupport {
        pos: 12,
        tag: 7,
        faces: [0, 0],
        geometry: checked_circle(Point3::new(0.0, 0.0, 0.0), 1.0),
    };
    let (_, range) = edge_curve(&mut ir, &support, &[], Some(&native), None);
    assert_eq!(range, Some([0.0, 1.5 * std::f64::consts::PI]));
}
