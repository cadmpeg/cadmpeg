// SPDX-License-Identifier: Apache-2.0
//! Analytic carriers and boundary checks for test fixtures.

use std::collections::HashMap;

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::eval::{admission::EvaluationAdmission, decode};
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, EllipseCurve, LineCurve, PlaneSurface,
    SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::Sense;

pub(crate) fn plane(origin: Point3, normal: Vector3, u_axis: Vector3) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(origin, normal, u_axis).expect("valid PlaneSurface fixture"),
    ))
}

pub(crate) fn cylinder_surface(
    origin: Point3,
    axis: Vector3,
    reference: Vector3,
    radius: f64,
) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(origin, axis, reference, radius)
            .expect("valid CylinderSurface fixture"),
    ))
}

pub(crate) fn sphere_surface(
    center: Point3,
    axis: Vector3,
    reference: Vector3,
    radius: f64,
) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(center, axis, reference, radius)
            .expect("valid SphereSurface fixture"),
    ))
}

pub(crate) fn cone_surface(
    origin: Point3,
    axis: Vector3,
    reference: Vector3,
    radius: f64,
    ratio: f64,
    half_angle: f64,
) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(origin, axis, reference, radius, ratio, half_angle)
            .expect("valid ConeSurface fixture"),
    ))
}

pub(crate) fn torus_surface(
    center: Point3,
    axis: Vector3,
    reference: Vector3,
    major_radius: f64,
    minor_radius: f64,
) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
        TorusSurface::try_new(center, axis, reference, major_radius, minor_radius)
            .expect("valid TorusSurface fixture"),
    ))
}

pub(crate) fn line_curve(origin: Point3, direction: Vector3) -> CurveGeometry {
    CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(origin, direction).expect("valid LineCurve fixture"),
    ))
}

pub(crate) fn circle_curve(
    center: Point3,
    axis: Vector3,
    reference: Vector3,
    radius: f64,
) -> CurveGeometry {
    CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(center, axis, reference, radius).expect("valid CircleCurve fixture"),
    ))
}

pub(crate) fn ellipse_curve(
    center: Point3,
    axis: Vector3,
    major_direction: Vector3,
    major_radius: f64,
    minor_radius: f64,
) -> CurveGeometry {
    CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
        EllipseCurve::try_new(center, axis, major_direction, major_radius, minor_radius)
            .expect("valid EllipseCurve fixture"),
    ))
}

pub(crate) fn line_pcurve(origin: Point2, direction: Point2) -> PcurveGeometry {
    PcurveGeometry::Line(LinePcurve::try_new(origin, direction).expect("valid LinePcurve fixture"))
}

/// The plane through `origin` with normal +Z and U along +X.
pub(crate) fn xy_plane(origin: Point3) -> SurfaceGeometry {
    plane(
        origin,
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
}

/// Asserts that each pcurve use states an interval that runs on the surface
/// from the start of its coedge to the end, and returns the number of uses.
#[track_caller]
pub(crate) fn assert_pcurve_uses_follow_their_coedges(
    geometry: &Topology,
    tolerance: f64,
) -> usize {
    macro_rules! by_id {
        ($arena:ident) => {
            geometry
                .$arena
                .iter()
                .map(|entry| (&entry.id, entry))
                .collect::<HashMap<_, _>>()
        };
    }
    let (points, vertices, edges) = (by_id!(points), by_id!(vertices), by_id!(edges));
    let (loops, faces) = (by_id!(loops), by_id!(faces));
    let (surfaces, pcurves) = (by_id!(surfaces), by_id!(pcurves));
    let mut uses = 0;
    let mut astray = Vec::new();
    for coedge in &geometry.coedges {
        let face = faces[&loops[&coedge.owner_loop].face];
        let surface = &surfaces[&face.surface].geometry;
        for use_ in &coedge.pcurves {
            uses += 1;
            let ends = edges[&coedge.edge].ends.as_ref().expect("edge ends");
            let mut ends = [&ends.start, &ends.end]
                .map(|vertex| points[&vertices[vertex].point].position().get());
            if coedge.sense == Sense::Reversed {
                ends.reverse();
            }
            let Some(range) = use_.parameter_range else {
                astray.push(format!("{} states no interval", coedge.id));
                continue;
            };
            let miss = range
                .endpoints()
                .map(|parameter| {
                    let pcurve = &pcurves[&use_.pcurve].geometry;
                    let uv = decode::pcurve_uv(EvaluationAdmission::Standard, pcurve, parameter)
                        .expect("pcurve point")
                        .get();
                    decode::surface_point(EvaluationAdmission::Standard, surface, uv.u, uv.v)
                        .expect("surface point")
                        .get()
                })
                .into_iter()
                .zip(ends)
                .map(|(point, end)| point.distance(end))
                .fold(0.0, f64::max);
            if miss > tolerance {
                astray.push(format!("{} misses its ends by {miss} mm", coedge.id));
            }
        }
    }
    assert!(astray.is_empty(), "{astray:#?}");
    uses
}
