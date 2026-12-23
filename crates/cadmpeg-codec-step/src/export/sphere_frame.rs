// SPDX-License-Identifier: Apache-2.0
//! The placement of a sphere record whose one face is bounded by one circle.
//!
//! A sphere's frame states its parameters, not its points. A loop on a circle
//! whose axis is not the frame's axis closes in parameter space without going
//! round it, and a consumer that takes such a loop as the rim of the face's
//! domain reads the small cap where the face is the rest of the sphere. A
//! frame on the circle's axis puts the loop round the sphere, where its
//! direction states the side.

use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::topology::Face;

use super::face_emit::ModelTables;
use super::{FastMap, FastSet};

/// The spheres to write in another frame, by surface.
///
/// A sphere is turned only where no record depends on its stored parameters:
/// it has one face, it supports no construction, and the face's loop states
/// no parameter-space curve.
pub(super) fn turned_spheres<'a>(tables: &ModelTables<'a>) -> FastMap<&'a str, SphereSurface> {
    // `None` marks a surface that more than one face uses.
    let mut faces: FastMap<&'a str, Option<&'a Face>> = FastMap::default();
    for face in &tables.ir.geometry.faces {
        faces
            .entry(face.surface.as_str())
            .and_modify(|only| *only = None)
            .or_insert(Some(face));
    }
    let supports: FastSet<&str> = tables
        .procedural_surfaces
        .values()
        .filter_map(|procedural| match procedural.definition() {
            ProceduralSurfaceDefinition::ParallelOffset(payload) => Some(payload.support()),
            ProceduralSurfaceDefinition::Offset(payload) => Some(payload.support()),
            ProceduralSurfaceDefinition::Subset(payload) => Some(payload.support()),
            ProceduralSurfaceDefinition::Replica { source, .. } => Some(source),
            ProceduralSurfaceDefinition::CurveBounded { support, .. } => Some(support),
            _ => None,
        })
        .map(SurfaceId::as_str)
        .collect();
    faces
        .into_iter()
        .filter_map(|(surface, face)| {
            if supports.contains(surface) || tables.procedural_surfaces.contains_key(surface) {
                return None;
            }
            Some((surface, turned(tables, face?)?))
        })
        .collect()
}

/// The sphere of `face` in the frame of its one bounding circle, when that
/// circle's axis differs from the sphere's.
fn turned(tables: &ModelTables<'_>, face: &Face) -> Option<SphereSurface> {
    let SolvedSurfaceGeometry::Sphere(sphere) = tables
        .surfaces
        .get(face.surface.as_str())?
        .geometry
        .solved()?
    else {
        return None;
    };
    // A negative radius is normalized through the written chart of the sphere.
    if sphere.radius().get() < 0.0 {
        return None;
    }
    let mut loops = face.loops.boundary()?.iter();
    let (Some(bound), None) = (loops.next(), loops.next()) else {
        return None;
    };
    let linear = tables.ir.tolerances.linear.get();
    let mut rim: Option<&CircleCurve> = None;
    for coedge in tables.loops.get(bound.as_str())?.coedges() {
        let coedge = tables.coedges.get(coedge.as_str())?;
        if !coedge.pcurves.is_empty() {
            return None;
        }
        let curve = tables.edges.get(coedge.edge.as_str())?.curve()?;
        let SolvedCurveGeometry::Circle(circle) =
            tables.curves.get(curve.as_str())?.geometry.solved()?
        else {
            return None;
        };
        let first = *rim.get_or_insert(circle);
        let axis = *first.frame().axis().as_raw();
        if first.center().get().distance(circle.center().get()) > linear
            || (first.radius().get() - circle.radius().get()).abs() > linear
            || axis.cross(*circle.frame().axis().as_raw()).norm() > PARALLEL_SINE
        {
            return None;
        }
    }
    let rim = rim?;
    let axis = *rim.frame().axis().as_raw();
    let offset = rim.center().get().vector_from(sphere.center().get());
    let turns = axis.cross(*sphere.frame().axis().as_raw()).norm() > PARALLEL_SINE;
    // Only a circle about an axis through the centre of the sphere lies on it
    // as a circle of latitude.
    (turns && offset.cross(axis).norm() <= linear)
        .then(|| SphereSurface::new(sphere.center(), *rim.frame(), sphere.radius()))
}

/// The largest sine of the angle between two axes taken as one.
const PARALLEL_SINE: f64 = 1.0e-9;

#[cfg(test)]
mod tests;
