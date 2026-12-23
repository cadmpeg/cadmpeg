// SPDX-License-Identifier: Apache-2.0
//! Analytic carriers and line pcurves for test fixtures.

use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

pub(crate) fn plane(origin: Point3, normal: Vector3, u_axis: Vector3) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(origin, normal, u_axis).expect("valid PlaneSurface fixture"),
    ))
}

/// The plane through `origin` with normal +Z and U along +X.
pub(crate) fn xy_plane(origin: Point3) -> SurfaceGeometry {
    plane(
        origin,
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
}

pub(crate) fn cylinder(
    origin: Point3,
    axis: Vector3,
    ref_direction: Vector3,
    radius: f64,
) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(origin, axis, ref_direction, radius)
            .expect("valid CylinderSurface fixture"),
    ))
}

pub(crate) fn line_pcurve(origin: [f64; 2], direction: [f64; 2]) -> PcurveGeometry {
    PcurveGeometry::Line(
        LinePcurve::try_new(
            Point2::new(origin[0], origin[1]),
            Point2::new(direction[0], direction[1]),
        )
        .expect("valid LinePcurve fixture"),
    )
}
