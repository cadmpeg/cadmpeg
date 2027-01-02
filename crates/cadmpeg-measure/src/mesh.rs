// SPDX-License-Identifier: Apache-2.0
//! Measures of a polygonal carrier: a triangle mesh placed in model space.
//!
//! An affine placement maps each triangle onto a triangle, so the area, the
//! vertex box and the fluxes of the placed mesh are closed-form sums over
//! its triangles. Vertices with equal stored coordinates are one vertex.
//! The mesh is closed when every side of a triangle between two different
//! vertices is used once in each direction.

use std::cmp::Ordering;
use std::collections::HashMap;

use cadmpeg_ir::geometry::sampled::PolygonalSurface;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::edge_balance::SenseUses;
use cadmpeg_ir::topology::Sense;

use crate::cached_values::Placement;
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::flux::{triangle_flux, Flux, FLUX};
use crate::geom::Aabb;
use crate::reason::UnavailableReason;
use crate::tolerance::MESH_FLUX_ROUNDING_UNITS;

#[derive(Debug, Clone, Copy)]
pub(crate) struct MeshFacts {
    pub(crate) area: f64,
    pub(crate) area_lever: f64,
    pub(crate) aabb: Aabb,
    pub(crate) closed: bool,
    pub(crate) flux: Option<Flux>,
}

fn no_corner() -> MeasureFailure {
    MeasureFailure::unavailable(
        UnavailableReason::EvaluationNoValue,
        None,
        "a triangle index does not address a mesh vertex",
    )
}

fn non_finite() -> MeasureFailure {
    MeasureFailure::unavailable(
        UnavailableReason::EvaluationNonFinite,
        None,
        "the placed mesh left the finite range",
    )
}

pub(crate) fn mesh_facts(
    eval: &Eval<'_, '_>,
    mesh: &PolygonalSurface,
    placement: Placement,
    origin: Option<Point3>,
) -> Measure<MeshFacts> {
    let vertices = mesh.vertices();
    let triangles = mesh.triangles();
    eval.charge(vertices.len())?;
    let points: Vec<Point3> = vertices
        .iter()
        .map(|vertex| placement.point(vertex.get()))
        .collect();
    let identity = vertex_identity(vertices.iter().map(|vertex| vertex.get()));
    eval.charge(triangles.len())?;
    let corners = |triangle: &[u32; 3]| -> Option<[Point3; 3]> {
        let mut found = [Point3::new(0.0, 0.0, 0.0); 3];
        for (slot, index) in found.iter_mut().zip(triangle) {
            *slot = *points.get(usize::try_from(*index).ok()?)?;
        }
        Some(found)
    };
    let mut area = 0.0;
    let mut perimeter = 0.0;
    let mut aabb: Option<Aabb> = None;
    for triangle in triangles {
        let Some([a, b, c]) = corners(triangle) else {
            return Err(no_corner());
        };
        let normal = b.vector_from(a).cross(c.vector_from(a));
        area += normal.norm() / 2.0;
        perimeter += a.distance(b) + b.distance(c) + c.distance(a);
        for corner in [a, b, c] {
            match &mut aabb {
                Some(aabb) => aabb.include(corner),
                None => aabb = Some(Aabb::of_point(corner)),
            }
        }
    }
    let Some(aabb) = aabb else {
        return Err(non_finite());
    };
    if !(area.is_finite() && perimeter.is_finite()) {
        return Err(non_finite());
    }
    eval.charge(triangles.len())?;
    let closed = closed(&identity, triangles);
    let flux = match origin {
        Some(origin) => {
            eval.charge(triangles.len())?;
            let mut value = [0.0; FLUX];
            let mut bound = [0.0; FLUX];
            for triangle in triangles {
                let Some(corners) = corners(triangle) else {
                    return Err(no_corner());
                };
                let (term, term_bound) = triangle_flux(corners, origin);
                for k in 0..FLUX {
                    value[k] += term[k];
                    bound[k] += term_bound[k];
                }
            }
            if value.iter().chain(&bound).any(|entry| !entry.is_finite()) {
                return Err(non_finite());
            }
            Some(Flux {
                value,
                error: bound.map(|bound| MESH_FLUX_ROUNDING_UNITS * f64::EPSILON * bound),
            })
        }
        None => None,
    };
    Ok(MeshFacts {
        area,
        area_lever: perimeter / 2.0,
        aabb,
        closed,
        flux,
    })
}

fn vertex_identity(vertices: impl Iterator<Item = Point3>) -> Vec<usize> {
    let mut first: HashMap<[u64; 3], usize> = HashMap::new();
    vertices
        .enumerate()
        .map(|(index, point)| {
            let key = [point.x, point.y, point.z].map(|coordinate| (coordinate + 0.0).to_bits());
            *first.entry(key).or_insert(index)
        })
        .collect()
}

fn closed(identity: &[usize], triangles: &[[u32; 3]]) -> bool {
    let mut sides: HashMap<(usize, usize), SenseUses> = HashMap::new();
    for triangle in triangles {
        let mut ids = [0; 3];
        for (slot, index) in ids.iter_mut().zip(triangle) {
            let Some(id) = usize::try_from(*index)
                .ok()
                .and_then(|index| identity.get(index).copied())
            else {
                return false;
            };
            *slot = id;
        }
        for k in 0..3 {
            let (start, end) = (ids[k], ids[(k + 1) % 3]);
            let (side, sense) = match start.cmp(&end) {
                Ordering::Less => ((start, end), Sense::Forward),
                Ordering::Greater => ((end, start), Sense::Reversed),
                Ordering::Equal => continue,
            };
            sides.entry(side).or_default().add(sense);
        }
    }
    sides.values().all(|uses| uses.once_each_way())
}

#[cfg(test)]
mod tests;
