// SPDX-License-Identifier: Apache-2.0
//! Analytic carriers and line pcurves for test fixtures.

use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};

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
