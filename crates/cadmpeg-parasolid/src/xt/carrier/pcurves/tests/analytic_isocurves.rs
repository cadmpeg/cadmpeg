// SPDX-License-Identifier: Apache-2.0
//! The chart lines of conics on surfaces of revolution.

use std::f64::consts::FRAC_PI_2;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface, EllipseCurve, SphereSurface};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point3, Vector3};

use super::super::exact_analytic_isocurve_pcurve;

#[test]
fn a_meridian_has_a_chart_line_as_far_as_the_poles() {
    let (curve, surface) = (
        CurveId::mint("test:meridian:curve#1").expect("identity grammar"),
        SurfaceId::mint("test:meridian:surface#1").expect("identity grammar"),
    );
    let origin = Point3::new(0.0, 0.0, 0.0);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    let sphere = SphereSurface::try_new(origin, Vector3::new(0.0, 0.0, 1.0), reference, 2.0)
        .expect("sphere");
    let circle = CircleCurve::try_new(origin, Vector3::new(0.0, -1.0, 0.0), reference, 2.0)
        .expect("great circle");
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface {
        id: surface.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere)),
        source_object: None,
    });
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
        parameter_range: None,
        source_object: None,
    });
    let index = ModelIndex::new_model_only(&ir);
    let line = |range| exact_analytic_isocurve_pcurve(&index, &curve, &surface, range, 1.0e-6);
    for range in [[-1.0, 1.0], [-FRAC_PI_2, FRAC_PI_2]] {
        let Some(PcurveGeometry::Line(line)) = line(range) else {
            panic!("the meridian stays between the poles over {range:?}");
        };
        assert!(line.origin().u.abs() < 1.0e-12 && line.origin().v.abs() < 1.0e-12);
        assert!(line.direction().as_raw().u == 0.0 && line.direction().as_raw().v == 1.0);
    }
    assert!(line([1.0, 2.0]).is_none());
}

#[test]
fn a_tilt_within_the_tolerance_keeps_the_chart_line_of_an_ellipse_on_a_cylinder() {
    let (curve, surface) = (
        CurveId::mint("test:tilt:curve#1").expect("identity grammar"),
        SurfaceId::mint("test:tilt:surface#1").expect("identity grammar"),
    );
    let reference = Vector3::new(1.0, 0.0, 0.0);
    let cylinder = CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        reference,
        2.0,
    )
    .expect("cylinder");
    let tilt: f64 = 1.0e-7;
    let ellipse = EllipseCurve::try_new(
        Point3::new(0.0, 0.0, 3.0),
        Vector3::new(-tilt.sin(), 0.0, tilt.cos()),
        Vector3::new(tilt.cos(), 0.0, tilt.sin()),
        2.0 / tilt.cos(),
        2.0,
    )
    .expect("ellipse");
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface {
        id: surface.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)),
        source_object: None,
    });
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)),
        parameter_range: None,
        source_object: None,
    });
    let index = ModelIndex::new_model_only(&ir);
    let image =
        |tolerance| exact_analytic_isocurve_pcurve(&index, &curve, &surface, [0.0, 1.0], tolerance);
    let Some(PcurveGeometry::Line(line)) = image(1.0e-6) else {
        panic!("the tilt moves the ellipse by 2e-7");
    };
    assert!(line.origin().u.abs() < 1.0e-12 && (line.origin().v - 3.0).abs() < 1.0e-12);
    assert!(line.direction().as_raw().u == 1.0 && line.direction().as_raw().v == 0.0);
    assert!(image(1.0e-8).is_none());
}
