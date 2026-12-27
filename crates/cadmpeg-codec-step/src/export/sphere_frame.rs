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

use cadmpeg_core::decode::extend_unique;
use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
use cadmpeg_ir::geometry::pcurve::image::meridian_poles;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{LoopId, SurfaceId};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::parallel;
use cadmpeg_ir::topology::{Face, LoopBoundary, Sense};

use super::face_emit::ModelTables;
use super::{FastMap, FastSet};

pub(super) fn turned_spheres<'a>(tables: &ModelTables<'a>) -> FastMap<&'a str, SphereSurface> {
    let mut faces: FastMap<&'a str, Option<&'a Face>> = FastMap::default();
    let stored = tables.ir.geometry.faces.iter();
    extend_unique(&mut faces, stored.map(|face| (face.surface.as_str(), face)));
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

fn turned(tables: &ModelTables<'_>, face: &Face) -> Option<SphereSurface> {
    let SolvedSurfaceGeometry::Sphere(sphere) = tables
        .surfaces
        .get(face.surface.as_str())?
        .geometry
        .solved()?
    else {
        return None;
    };
    if sphere.radius().get() < 0.0 {
        return None;
    }
    let mut first: Option<&CircleCurve> = None;
    for bound in face.loops.boundary()?.iter() {
        let rim = latitude_rim(tables, sphere.center().get(), bound)?;
        let axes = [*rim.frame().axis(), *sphere.frame().axis()];
        if parallel::directions(axes[0], axes[1], PARALLEL_SINE).is_some() {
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
        if first.center().get().distance(circle.center().get()) > linear
            || (first.radius().get() - circle.radius().get()).abs() > linear
            || parallel::directions(*first.frame().axis(), *circle.frame().axis(), PARALLEL_SINE)
                .is_none()
        {
            return None;
        }
    }
    let rim = rim?;
    let offset = rim.center().get().vector_from(center);
    (offset.cross(*rim.frame().axis().as_raw()).norm() <= linear).then_some(rim)
}

pub(super) struct RevolvedSphere<'a> {
    pub(super) sphere: SphereSurface,
    pub(super) reversed: bool,
    pub(super) profile: &'a str,
    pub(super) construction: &'a str,
}

pub(super) fn revolved_sphere<'a>(
    tables: &ModelTables<'a>,
    face: &Face,
) -> Option<Result<RevolvedSphere<'a>, &'static str>> {
    let source = tables
        .procedural_surfaces
        .get(face.surface.as_str())
        .copied()?;
    let ProceduralSurfaceDefinition::AxisRevolution(spin) = source.definition() else {
        return None;
    };
    let curve = tables.curves.get(spin.directrix().as_str()).copied()?;
    let SolvedCurveGeometry::Circle(profile) = curve.geometry.solved()? else {
        return None;
    };
    let axis = *spin.axis_direction().as_raw();
    let center = profile.center().get();
    let linear = tables.ir.tolerances.linear.get();
    if center
        .vector_from(spin.axis_origin().get())
        .cross(axis)
        .norm()
        > linear
        || profile.frame().axis().as_raw().dot(axis).abs() > PARALLEL_SINE
    {
        return None;
    }
    Some((|| {
        let range = curve
            .parameter_range
            .ok_or("the profile states no single normal branch")?
            .endpoints();
        let a = profile.frame().reference().as_raw().dot(axis);
        let b = profile
            .frame()
            .axis()
            .as_raw()
            .cross(*profile.frame().reference().as_raw())
            .dot(axis);
        let phase = b.portable_atan2(a);
        let latitude = std::f64::consts::FRAC_PI_2 - phase;
        if range[1] - range[0] > std::f64::consts::PI + PARAMETER_ROUNDING
            || meridian_poles(range, latitude, PARAMETER_ROUNDING)
                .next()
                .is_some()
        {
            return Err("the profile crosses a pole and states opposite normals");
        }
        let middle = range[0] + (range[1] - range[0]) * 0.5;
        // The neutral revolution uses angle then profile: (axis × radial) × tangent.
        let outward = -a * middle.portable_sin() + b * middle.portable_cos();
        if outward.abs() <= PARALLEL_SINE {
            return Err("the profile has no regular normal in its bounds");
        }
        let sphere = SphereSurface::try_new(
            center,
            *profile.frame().axis().as_raw(),
            *profile.frame().reference().as_raw(),
            profile.radius().get(),
        )
        .map_err(|_| "the sphere has no finite frame")?;
        let bounds = face
            .loops
            .boundary()
            .ok_or("the face boundary is incomplete")?;
        if bounds.is_empty()
            && (range[1] - range[0] - std::f64::consts::PI).abs() > PARAMETER_ROUNDING
        {
            return Err("the profile states only part of the whole sphere");
        }
        let mut rim = None;
        for bound in bounds.iter() {
            let Some(lp) = tables.loops.get(bound.as_str()) else {
                return Err("a face loop is absent");
            };
            if matches!(lp.boundary, LoopBoundary::Vertex { .. }) {
                continue;
            }
            if let Some(circle) = winding_rim(tables, &sphere, bound) {
                rim.get_or_insert(circle);
            }
        }
        let sphere = if let Some(rim) = rim {
            SphereSurface::new(sphere.center(), *rim.frame(), sphere.radius())
        } else if bounds.is_empty()
            || bounds.iter().all(|id| {
                tables
                    .loops
                    .get(id.as_str())
                    .is_some_and(|lp| matches!(lp.boundary, LoopBoundary::Vertex { .. }))
            })
        {
            SphereSurface::try_new(
                center,
                axis,
                *spin.axis_direction().derived_reference().as_raw(),
                sphere.radius().get(),
            )
            .map_err(|_| "the sphere has no finite frame")?
        } else {
            return Err("no loop supplies a sphere axis with one winding");
        };
        for bound in bounds.iter() {
            let lp = tables
                .loops
                .get(bound.as_str())
                .ok_or("a face loop is absent")?;
            for id in lp.coedges() {
                if tables
                    .coedges
                    .get(id.as_str())
                    .is_some_and(|coedge| !coedge.pcurves.is_empty())
                {
                    return Err("a stored parameter curve uses the revolution chart");
                }
            }
        }
        Ok(RevolvedSphere {
            sphere,
            reversed: outward < 0.0,
            profile: curve.id.as_str(),
            construction: source.id.as_str(),
        })
    })())
}

fn winding_rim<'t>(
    tables: &'t ModelTables<'_>,
    sphere: &SphereSurface,
    id: &LoopId,
) -> Option<&'t CircleCurve> {
    let rim = latitude_rim(tables, sphere.center().get(), id)?;
    let height = rim.center().get().distance(sphere.center().get());
    let radial = rim.radius().get();
    if (height.hypot(radial) - sphere.radius().get()).abs() > tables.ir.tolerances.linear.get() {
        return None;
    }
    let mut angle = 0.0;
    for id in tables.loops.get(id.as_str())?.coedges() {
        let coedge = tables.coedges.get(id.as_str())?;
        let edge = tables.edges.get(coedge.edge.as_str())?;
        let SolvedCurveGeometry::Circle(circle) = tables
            .curves
            .get(edge.curve()?.as_str())?
            .geometry
            .solved()?
        else {
            return None;
        };
        let [start, end] = edge.param_range()?.get();
        let aligned = circle
            .frame()
            .axis()
            .as_raw()
            .dot(*rim.frame().axis().as_raw())
            > 0.0;
        angle += (end - start)
            * if aligned == (coedge.sense == Sense::Forward) {
                1.0
            } else {
                -1.0
            };
    }
    ((angle.abs() - std::f64::consts::TAU).abs() <= PARAMETER_ROUNDING).then_some(rim)
}

const PARALLEL_SINE: f64 = 1.0e-9;
const PARAMETER_ROUNDING: f64 = 1.0e-9;

#[cfg(test)]
mod tests;
