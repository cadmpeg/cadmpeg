// SPDX-License-Identifier: Apache-2.0
//! Inline pick carriers.

use cadmpeg_ir::geometry::{
    InlineCurve, InlineSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
};

/// Copies a stored carrier into a pick witness.
pub(super) fn curve(value: &SolvedCurveGeometry) -> Option<InlineCurve> {
    Some(match value {
        SolvedCurveGeometry::Line(v) => InlineCurve::Line(*v),
        SolvedCurveGeometry::Circle(v) => InlineCurve::Circle(*v),
        SolvedCurveGeometry::Ellipse(v) => InlineCurve::Ellipse(*v),
        SolvedCurveGeometry::Parabola(v) => InlineCurve::Parabola(*v),
        SolvedCurveGeometry::Hyperbola(v) => InlineCurve::Hyperbola(*v),
        SolvedCurveGeometry::Nurbs(v) => InlineCurve::Nurbs(v.clone()),
        SolvedCurveGeometry::Polyline(v) => InlineCurve::Polyline(v.clone()),
        SolvedCurveGeometry::Transformed(v) => InlineCurve::Transformed {
            basis: Box::new(curve(v.basis())?),
            transform: *v.transform(),
        },
        _ => return None,
    })
}

/// Copies a stored carrier into a pick witness.
pub(super) fn surface(value: &SolvedSurfaceGeometry) -> Option<InlineSurface> {
    Some(match value {
        SolvedSurfaceGeometry::Plane(v) => InlineSurface::Plane(*v),
        SolvedSurfaceGeometry::Cylinder(v) => InlineSurface::Cylinder(*v),
        SolvedSurfaceGeometry::Cone(v) => InlineSurface::Cone(*v),
        SolvedSurfaceGeometry::Sphere(v) => InlineSurface::Sphere(*v),
        SolvedSurfaceGeometry::Torus(v) => InlineSurface::Torus(*v),
        SolvedSurfaceGeometry::Nurbs(v) => InlineSurface::Nurbs(v.clone()),
        SolvedSurfaceGeometry::Polygonal(v) => InlineSurface::Polygonal(v.clone()),
        SolvedSurfaceGeometry::Transformed(v) => InlineSurface::Transformed {
            basis: Box::new(surface(v.basis())?),
            transform: *v.transform(),
        },
        SolvedSurfaceGeometry::Unknown { .. } => return None,
    })
}
