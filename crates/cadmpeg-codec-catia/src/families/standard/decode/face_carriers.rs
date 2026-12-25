// SPDX-License-Identifier: Apache-2.0
//! Faces whose record states no surface, and the binding of a candidate surface
//! to them from the points of their boundary.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::Face;
use cadmpeg_ir::{annotations::AnnotationStorage, AnnotationBuilder};

use super::{
    has_unknown_surface, invariant_face_carrier_bindings, point_on_nurbs_surface,
    NURBS_SURFACE_MEMBERSHIP_TOLERANCE,
};
use crate::families::a5a8::records::FreeformSurface;
use crate::families::standard::records::StandardFaceBounds;
use crate::places::Places;

/// The least number of distinct boundary points that bind a spline surface.
const SPLINE_WITNESSES: usize = 3;

/// The places of a face with an unknown surface and of that surface.
#[derive(Clone, Copy)]
pub(super) struct UnknownFace {
    pub(super) face: usize,
    pub(super) surface: usize,
}

pub(super) fn unknown_faces(ir: &CadIr, places: &Places) -> Vec<UnknownFace> {
    let unknown = |(face, value): (usize, &Face)| {
        let surface = *places.surfaces.get(&value.surface)?;
        matches!(
            ir.geometry.surfaces[surface].geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
        )
        .then_some(UnknownFace { face, surface })
    };
    ir.geometry
        .faces
        .iter()
        .enumerate()
        .filter_map(unknown)
        .collect()
}

/// The ordinal of a face in the standard face population.
pub(super) fn standard_ordinal(face: &Face) -> Option<usize> {
    let ordinal = face.id.as_str().strip_prefix("catia:standard:face#")?;
    ordinal.parse().ok()
}

/// The distinct boundary points of a face: its vertices and the middle of each
/// edge with an evaluated interval. `None` where a part of its boundary is not
/// in the document.
pub(super) fn boundary_witnesses(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    places: &Places,
    face: &Face,
) -> Result<Option<Vec<Point3>>, CodecError> {
    let mut points = Vec::<Point3>::new();
    let mut add = |point: Point3| {
        let near = |stored: &Point3| stored.distance(point) <= NURBS_SURFACE_MEMBERSHIP_TOLERANCE;
        if !points.iter().any(near) {
            points.push(point);
        }
    };
    for boundary in face.loops.stated() {
        let (Some(&place), Some(uses)) = (places.loops.get(boundary), places.uses(ir, boundary))
        else {
            return Ok(None);
        };
        for vertex in ir.geometry.loops[place].vertices() {
            let Some(point) = places.vertex_point(ir, vertex) else {
                return Ok(None);
            };
            add(point);
        }
        for (_, edge) in uses {
            for vertex in ir.geometry.edges[edge].vertices() {
                let Some(point) = places.vertex_point(ir, vertex) else {
                    return Ok(None);
                };
                add(point);
            }
            let middle = places.point_along(EvaluationAdmission::Decode(ctx), ir, edge, 0.5)?;
            if let Some(middle) = middle {
                add(middle);
            }
        }
    }
    Ok(Some(points))
}

/// Writes one candidate surface to the surface at each place.
pub(super) fn write_carriers(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl AnnotationStorage>,
    bindings: impl IntoIterator<Item = (usize, SolvedSurfaceGeometry)>,
) -> Result<usize, CodecError> {
    let mut count = 0;
    for (place, geometry) in bindings {
        let surface = &mut ir.geometry.surfaces[place];
        surface.geometry = SurfaceGeometry::Solved(geometry);
        annotations.derived(&surface.id, "geometry")?;
        count += 1;
    }
    Ok(count)
}

/// A face owner record: its model-space box and the places of the spline
/// carriers that its chart rectangle admits.
pub(super) struct CarrierOwner {
    pub(super) bounds: [[f32; 2]; 3],
    pub(super) carriers: Vec<usize>,
}

impl CarrierOwner {
    pub(super) fn contains(&self, face: &StandardFaceBounds) -> bool {
        (0..3).all(|axis| {
            let lower = face.aabb_center[axis].get() - face.aabb_half_extents[axis].get();
            let upper = face.aabb_center[axis].get() + face.aabb_half_extents[axis].get();
            let [least, greatest] = self.bounds[axis].map(f64::from);
            lower >= least - NURBS_SURFACE_MEMBERSHIP_TOLERANCE
                && upper <= greatest + NURBS_SURFACE_MEMBERSHIP_TOLERANCE
        })
    }
}

/// Binds spline carriers to the standard faces with unknown surfaces. An owner
/// admits a face inside its box, with each of its carriers that holds the
/// boundary points of the face. A face takes the carrier that it has in every
/// assignment of distinct owners to all these faces.
pub(super) fn bind_owned_carriers(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl AnnotationStorage>,
    face_bounds: &[Option<StandardFaceBounds>],
    owners: &[CarrierOwner],
    carriers: &[FreeformSurface],
    budget: &WorkBudget,
) -> Result<usize, CodecError> {
    if !has_unknown_surface(ir) {
        return Ok(0);
    }
    let places = Places::new(ir);
    let faces: Vec<_> = unknown_faces(ir, &places)
        .into_iter()
        .filter_map(|item| Some((item, standard_ordinal(&ir.geometry.faces[item.face])?)))
        .collect();
    if faces.is_empty() {
        return Ok(0);
    }
    let mut domains = Vec::new();
    for &(item, ordinal) in &faces {
        // Each face needs an owner, so one face without a candidate leaves none
        // of them bound.
        let Some(Some(bounds)) = face_bounds.get(ordinal) else {
            return Ok(0);
        };
        let face = &ir.geometry.faces[item.face];
        let Some(points) = boundary_witnesses(ctx, ir, &places, face)?
            .filter(|points| points.len() >= SPLINE_WITNESSES)
        else {
            return Ok(0);
        };
        let mut membership = HashMap::<usize, bool>::new();
        let mut domain = Vec::new();
        for (place, owner) in owners.iter().enumerate() {
            if owner.carriers.is_empty() || !owner.contains(bounds) {
                continue;
            }
            let mut admitted = Vec::new();
            for &carrier in &owner.carriers {
                let holds = if let Some(&known) = membership.get(&carrier) {
                    known
                } else {
                    if !budget.charge() {
                        return Ok(0);
                    }
                    let holds = holds_all(ctx, &points, &carriers[carrier])?;
                    membership.insert(carrier, holds);
                    holds
                };
                if holds {
                    admitted.push(carrier);
                }
            }
            if !admitted.is_empty() {
                domain.push((place, admitted));
            }
        }
        if domain.is_empty() {
            return Ok(0);
        }
        domains.push(domain);
    }
    let Some(bindings) = invariant_face_carrier_bindings(ctx, &domains, owners.len(), budget)?
    else {
        return Ok(0);
    };
    let bound = faces
        .iter()
        .zip(bindings)
        .filter_map(|((item, _), carrier)| {
            let geometry = carriers[carrier?].geometry.clone();
            Some((item.surface, SolvedSurfaceGeometry::Nurbs(geometry)))
        });
    write_carriers(ir, annotations, bound)
}

fn holds_all(
    ctx: &DecodeContext<'_>,
    points: &[Point3],
    carrier: &FreeformSurface,
) -> Result<bool, CodecError> {
    for point in points {
        if !point_on_nurbs_surface(ctx, *point, &carrier.geometry)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The one candidate that each surface takes from all its faces.
pub(super) fn agreed<T: Copy + PartialEq>(
    votes: impl IntoIterator<Item = (usize, T)>,
) -> HashMap<usize, T> {
    let mut agreed = HashMap::new();
    let mut conflicts = HashSet::new();
    for (surface, vote) in votes {
        if *agreed.entry(surface).or_insert(vote) != vote {
            conflicts.insert(surface);
        }
    }
    agreed.retain(|surface, _| !conflicts.contains(surface));
    agreed
}

#[cfg(test)]
mod tests {
    use super::{agreed, boundary_witnesses};
    use crate::places::Places;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::ids::{FaceId, LoopId, PointId, ShellId, SurfaceId, VertexId};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::topology::{Face, FaceLoops, Loop, LoopBoundary, Point, Sense, Vertex};
    use cadmpeg_ir::units::FinitePoint3;

    #[test]
    fn face_vertex_witness_includes_vertex_only_loops() {
        let face_id = FaceId::mint("catia:test:face#pole").expect("face id");
        let loop_id = LoopId::mint("catia:test:loop#pole").expect("loop id");
        let vertex_id = VertexId::mint("catia:test:vertex#pole").expect("vertex id");
        let point_id = PointId::mint("catia:test:point#pole").expect("point id");
        let mut ir = CadIr::empty();
        ir.geometry.points.push(Point::new(
            point_id.clone(),
            FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).expect("finite point"),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: vertex_id.clone(),
            point: point_id,
            tolerance: None,
        });
        ir.geometry.loops.push(Loop {
            id: loop_id.clone(),
            face: face_id.clone(),
            boundary: LoopBoundary::Vertex {
                vertex: vertex_id,
                pcurves: Vec::new(),
            },
        });
        ir.geometry.faces.push(Face {
            id: face_id,
            shell: ShellId::mint("catia:test:shell#pole").expect("shell id"),
            surface: SurfaceId::mint("catia:test:surface#pole").expect("surface id"),
            sense: Sense::Forward,
            loops: FaceLoops::unspecified(vec![loop_id]),
            name: None,
            color: None,
            tolerance: None,
        });
        let witnesses = |ir: &CadIr| {
            crate::test_support::with_service_context(|ctx| {
                boundary_witnesses(ctx, ir, &Places::new(ir), &ir.geometry.faces[0])
            })
            .expect("no limit")
        };
        let points = witnesses(&ir).expect("complete boundary");
        assert_eq!(points.len(), 1);
        assert!((points[0].z - 3.0).abs() < 1.0e-12);
        ir.geometry.points.clear();
        assert!(witnesses(&ir).is_none());
    }

    #[test]
    fn a_surface_whose_faces_take_two_candidates_takes_none() {
        let votes = agreed([(0, 7), (1, 7), (0, 7), (1, 8)]);
        assert_eq!(votes, std::collections::HashMap::from([(0, 7)]));
    }
}
