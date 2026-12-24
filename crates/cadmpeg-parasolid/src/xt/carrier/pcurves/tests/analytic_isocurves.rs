// SPDX-License-Identifier: Apache-2.0
//! The chart line of a circle on a sphere.

use std::f64::consts::FRAC_PI_2;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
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
