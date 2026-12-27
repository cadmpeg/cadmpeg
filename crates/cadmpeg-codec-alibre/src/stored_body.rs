// SPDX-License-Identifier: Apache-2.0
//! The stored faces of the one body that one feature made.
//!
//! A setting that no record is known to state can still show in the faces that
//! the feature made. The faces show the feature alone only where no other
//! feature can have changed them.

use std::collections::BTreeMap;

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::{ProceduralSurface, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Face;

use crate::frame::{Frame, Vec2, Vec3};
use crate::history::{History, Operation};

#[derive(Debug, PartialEq)]
pub(crate) enum Unproven {
    Reason(&'static str),
    Limit(ResourceLimit),
}

impl From<ResourceLimit> for Unproven {
    fn from(limit: ResourceLimit) -> Self {
        Self::Limit(limit)
    }
}

pub(crate) struct StoredFace<'a> {
    pub(crate) surface: &'a SolvedSurfaceGeometry,
    pub(crate) fit: f64,
}

impl StoredFace<'_> {
    pub(crate) fn holds(&self, point: Point3, limit: f64) -> bool {
        self.surface
            .signed_distance(point)
            .is_some_and(|distance| distance.abs() <= limit)
    }
}

/// Each face of `ir` with the geometry of its surface.
pub(crate) fn faces_with_surfaces(
    ir: &CadIr,
) -> impl Iterator<Item = (&Face, Option<&SurfaceGeometry>)> {
    let surfaces: BTreeMap<_, _> = ir
        .geometry
        .surfaces
        .iter()
        .map(|surface| (&surface.id, &surface.geometry))
        .collect();
    ir.geometry
        .faces
        .iter()
        .map(move |face| (face, surfaces.get(&face.surface).copied()))
}

/// The origin and the normal of a plane, without the sense of a face on it.
pub(crate) fn plane_value(plane: &PlaneSurface) -> (Vec3, Vec3) {
    (
        plane.origin().get().into(),
        (*plane.frame().axis().as_raw()).into(),
    )
}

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
    let constructions: BTreeMap<_, _> = ir
        .geometry
        .procedural_surfaces
        .iter()
        .map(|construction| (&construction.id, construction))
        .collect();
    faces_with_surfaces(ir)
        .map(|(_, geometry)| {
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

pub(crate) fn placed(frame: &Frame, [u, v]: Vec2) -> Point3 {
    Point3::from(frame.origin) + Vector3::from(frame.x).scale(u) + Vector3::from(frame.y).scale(v)
}

pub(crate) fn height(frame: &Frame, point: Point3) -> f64 {
    point
        .vector_from(Point3::from(frame.origin))
        .dot(Vector3::from(frame.z))
}
