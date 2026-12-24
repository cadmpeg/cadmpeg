// SPDX-License-Identifier: Apache-2.0
//! The stored faces of the one body that one feature made.
//!
//! A setting that no record is known to state can still show in the faces that
//! the feature made. The faces show the feature alone only where no other
//! feature can have changed them.

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::{ProceduralSurface, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};

use crate::history::{Frame, History, Operation, Vec2};

/// Why the stored faces prove nothing.
#[derive(Debug, PartialEq)]
pub(crate) enum Unproven {
    /// What the faces, the sections or the path do not show.
    Reason(&'static str),
    /// The decode session refused an evaluation.
    Limit(ResourceLimit),
}

impl From<ResourceLimit> for Unproven {
    fn from(limit: ResourceLimit) -> Self {
        Self::Limit(limit)
    }
}

/// The surface of one stored face.
pub(crate) struct StoredFace<'a> {
    pub(crate) surface: &'a SolvedSurfaceGeometry,
    /// The distance within which the surface fits the exact one: the fit
    /// tolerance of a solved cache, or zero.
    pub(crate) fit: f64,
}

/// The faces of the body that the feature at `at` made, where it is the only
/// feature of `history` that makes or changes a body.
pub(crate) fn faces_of<'a>(
    ir: &'a CadIr,
    history: &History,
    at: usize,
) -> Result<Vec<StoredFace<'a>>, Unproven> {
    let alone = history.features.iter().enumerate().all(|(index, feature)| {
        index == at
            || matches!(
                feature.operation,
                Operation::Origin(_)
                    | Operation::Axis { .. }
                    | Operation::Plane { .. }
                    | Operation::OffsetPlane { .. }
                    | Operation::Sketch(_)
                    | Operation::SpatialSketch(_)
            )
    });
    if !alone || history.first_unread.is_some() {
        return Err(Unproven::Reason(
            "another feature of the part can have changed the stored faces",
        ));
    }
    if ir.geometry.bodies.len() != 1 {
        return Err(Unproven::Reason("the part does not store one body"));
    }
    let surfaces: BTreeMap<_, _> = ir
        .geometry
        .surfaces
        .iter()
        .map(|surface| (&surface.id, &surface.geometry))
        .collect();
    let constructions: BTreeMap<_, _> = ir
        .geometry
        .procedural_surfaces
        .iter()
        .map(|construction| (&construction.id, construction))
        .collect();
    ir.geometry
        .faces
        .iter()
        .map(|face| {
            let geometry = surfaces.get(&face.surface).copied();
            let surface = geometry
                .and_then(SurfaceGeometry::solved)
                .ok_or(Unproven::Reason("a stored face has no solved surface"))?;
            let own = match surface {
                SolvedSurfaceGeometry::Nurbs(nurbs) => nurbs.cache_fit_tolerance(),
                _ => None,
            };
            let fit = geometry
                .and_then(SurfaceGeometry::procedural_construction)
                .and_then(|id| constructions.get(id).copied())
                .and_then(ProceduralSurface::cache_fit_tolerance)
                .or(own);
            Ok(StoredFace {
                surface,
                fit: fit.map_or(0.0, FitTolerance::get),
            })
        })
        .collect()
}

/// The point `[u, v]` of a sketch with `frame`, in the frame of the part.
pub(crate) fn placed(frame: &Frame, [u, v]: Vec2) -> Point3 {
    Point3::from(frame.origin) + Vector3::from(frame.x).scale(u) + Vector3::from(frame.y).scale(v)
}

/// The turn of an arc, counterclockwise about its centre from `start` to
/// `end`.
pub(crate) fn turn_of(center: Vec2, start: Vec2, end: Vec2) -> f64 {
    let angle = |at: Vec2| (at[1] - center[1]).portable_atan2(at[0] - center[0]);
    (angle(end) - angle(start)).rem_euclid(TAU)
}

/// The signed distance of `point` from the plane of a sketch with `frame`.
pub(crate) fn height(frame: &Frame, point: Point3) -> f64 {
    point
        .vector_from(Point3::from(frame.origin))
        .dot(Vector3::from(frame.z))
}

/// The distance of `point` from `plane`.
pub(crate) fn plane_distance(plane: &PlaneSurface, point: Point3) -> f64 {
    point
        .vector_from(plane.origin().get())
        .dot(*plane.frame().axis().as_raw())
        .abs()
}
