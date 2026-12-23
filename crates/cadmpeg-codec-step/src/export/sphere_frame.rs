// SPDX-License-Identifier: Apache-2.0
//! The placement of a sphere record whose face is bounded by circles.
//!
//! A sphere's frame states its parameters, not its points. A loop on a circle
//! closes in parameter space without going round the sphere when the frame's
//! axis passes outside the circle's cap, and a consumer that takes such a loop
//! as the rim of the face's domain can read the cap where the face is the rest
//! of the sphere. A frame on a circle's axis puts that loop round the sphere,
//! where its direction states the side. One such loop is enough.
//!
//! A face with a loop that is not one circle keeps the stored frame, as does
//! a torus.

use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{LoopId, SurfaceId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::Face;

use super::face_emit::ModelTables;
use super::{FastMap, FastSet};

/// The spheres to write in another frame, by surface.
///
/// A sphere is turned only where no record depends on its stored parameters:
/// it has one face, it supports no construction, and no loop of the face
/// states a parameter-space curve.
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

/// The sphere of `face` in the frame of its first bounding circle, when each
/// loop is a circle and none of them shares the sphere's axis.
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
    let mut first: Option<&CircleCurve> = None;
    for bound in face.loops.boundary()?.iter() {
        let rim = latitude_rim(tables, sphere.center().get(), bound)?;
        let across = rim
            .frame()
            .axis()
            .as_raw()
            .cross(*sphere.frame().axis().as_raw())
            .norm();
        if across <= PARALLEL_SINE {
            return None;
        }
        first.get_or_insert(rim);
    }
    Some(SphereSurface::new(
        sphere.center(),
        *first?.frame(),
        sphere.radius(),
    ))
}

/// The one circle that the loop `bound` runs on, when its axis passes through
/// `center`, so that it is a circle of latitude of a sphere about `center`,
/// and no coedge of the loop states a parameter-space curve.
fn latitude_rim<'t>(
    tables: &'t ModelTables<'_>,
    center: Point3,
    bound: &LoopId,
) -> Option<&'t CircleCurve> {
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
    let offset = rim.center().get().vector_from(center);
    (offset.cross(*rim.frame().axis().as_raw()).norm() <= linear).then_some(rim)
}

/// The largest sine of the angle between two axes taken as one.
const PARALLEL_SINE: f64 = 1.0e-9;

#[cfg(test)]
mod tests;
