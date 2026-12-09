// SPDX-License-Identifier: Apache-2.0
//! The periodic seams of a decoded graph: the ruling that joins the two closed
//! circles of a complete cylindrical face, and the two meridians that join the
//! poles of a complete spherical face. A seam is derived only where the
//! reference point of each circle gives it, and only where the seam it gives
//! matches the stored position of every fixed circle vertex.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::annotations::{AnnotationBuilder, AnnotationKey, Annotations};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, VertexId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{Coedge, Edge, FaceBoundary, Point, Sense, Vertex};
use cadmpeg_ir::Exactness;

use super::{
    admit_brep_entity, has_sphere_surface, pcurve_namespace, vertex_positions, Brep,
    EPS_POINT_DISTANCE, LINEAR_RESOLUTION_MM,
};

/// One closed circle of a complete cylindrical face and its vertex.
struct SeamEnd {
    edge: EdgeId,
    vertex: VertexId,
    center: Point3,
    radius: f64,
    /// `center - ref_direction * radius` of the cylinder (§6).
    reference_point: Point3,
}

/// A complete cylindrical face whose two closed circles a derived seam joins.
struct SeamCandidate {
    face: FaceId,
    loops: [LoopId; 2],
    circles: [CoedgeId; 2],
    ends: [SeamEnd; 2],
    axis: cadmpeg_ir::math::Vector3,
}

/// The seam's two endpoints, and for each end whether its vertex keeps its
/// position.
///
/// A circle vertex is fixed when the file stores its point or another edge
/// also ends at it, and a fixed vertex keeps its position. When a fixed vertex
/// lies off its reference point, the seam is the ruling through it; `None`
/// when another fixed vertex lies off that ruling.
fn seam_endpoints(
    candidate: &SeamCandidate,
    vertex_edges: &HashMap<VertexId, Vec<EdgeId>>,
    vertex_position: impl Fn(&VertexId) -> Option<Point3>,
    stored: impl Fn(&VertexId) -> bool,
) -> Option<([Point3; 2], [bool; 2])> {
    let fixed = candidate.ends.each_ref().map(|end| {
        stored(&end.vertex)
            || vertex_edges
                .get(&end.vertex)
                .is_some_and(|edges| edges.iter().any(|edge| *edge != end.edge))
    });
    let positions = candidate
        .ends
        .each_ref()
        .map(|end| vertex_position(&end.vertex));
    let anchor = candidate
        .ends
        .iter()
        .zip(positions.iter().zip(fixed))
        .find_map(|(end, (position, fixed))| {
            let position = (*position).filter(|_| fixed)?;
            (position.distance(end.reference_point) > LINEAR_RESOLUTION_MM)
                .then_some((end, position))
        });
    let Some((anchor_end, anchor)) = anchor else {
        return Some((
            candidate.ends.each_ref().map(|end| end.reference_point),
            fixed,
        ));
    };
    let offset = anchor.vector_from(anchor_end.center);
    let ruling = (offset + candidate.axis.scale(-offset.dot(candidate.axis))).unit()?;
    let seam = candidate
        .ends
        .each_ref()
        .map(|end| end.center.translated(ruling, end.radius));
    let off_ruling =
        positions
            .iter()
            .zip(seam.iter().zip(fixed))
            .any(|(position, (point, fixed))| {
                fixed
                    && position
                        .is_some_and(|position| position.distance(*point) > LINEAR_RESOLUTION_MM)
            });
    (!off_ruling).then_some((seam, fixed))
}

/// Whether the annotations state a point's position as read from the file.
fn position_is_stored(annotations: &Annotations, point: &PointId) -> bool {
    annotations
        .exactness()
        .get(point.as_str())
        .is_none_or(|note| {
            note.fields()
                .get("position")
                .copied()
                .unwrap_or_else(|| note.entity())
                == Exactness::ByteExact
        })
}

pub(super) fn synthesize_cylinder_seams(
    ctx: &DecodeContext<'_>,
    out: &mut Brep,
    annotations: &mut AnnotationBuilder,
) -> Result<(), cadmpeg_core::CodecError> {
    let surfaces = out
        .surfaces
        .iter()
        .map(|surface| (&surface.id, surface))
        .collect::<std::collections::HashMap<_, _>>();
    let loops = out
        .loops
        .iter()
        .map(|lp| (&lp.id, lp))
        .collect::<std::collections::HashMap<_, _>>();
    let coedges = out
        .coedges
        .iter()
        .map(|coedge| (&coedge.id, coedge))
        .collect::<std::collections::HashMap<_, _>>();
    let edges = out
        .edges
        .iter()
        .map(|edge| (&edge.id, edge))
        .collect::<std::collections::HashMap<_, _>>();
    let curves = out
        .curves
        .iter()
        .map(|curve| (&curve.id, curve))
        .collect::<std::collections::HashMap<_, _>>();
    let mut candidates = Vec::new();
    for face in &out.faces {
        let Some(surface) = surfaces.get(&face.surface) else {
            continue;
        };
        let Some(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) = surface.geometry.solved()
        else {
            continue;
        };
        let ref_direction = *cylinder_surface.frame().reference().as_raw();
        let Some(face_loops) = face.loops.boundary().filter(|loops| loops.len() == 2) else {
            continue;
        };
        let mut members = face_loops.iter();
        let (Some(a), Some(b)) = (
            members.next().and_then(|id| loops.get(id)),
            members.next().and_then(|id| loops.get(id)),
        ) else {
            continue;
        };
        if a.coedges().len() != 1 || b.coedges().len() != 1 {
            continue;
        }
        let Some(ca) = coedges.get(&a.coedges()[0]) else {
            continue;
        };
        let Some(cb) = coedges.get(&b.coedges()[0]) else {
            continue;
        };
        let Some(ea) = edges.get(&ca.edge) else {
            continue;
        };
        let Some(eb) = edges.get(&cb.edge) else {
            continue;
        };
        let seam_end = |edge: &Edge| {
            if edge.ends.as_ref().is_none_or(|ends| ends.start != ends.end) {
                return None;
            }
            let curve = curves.get(edge.curve()?)?;
            let Some(SolvedCurveGeometry::Circle(circle_curve)) = curve.geometry.solved() else {
                return None;
            };
            let center = circle_curve.center().get();
            let radius = circle_curve.radius().get();
            Some(SeamEnd {
                edge: edge.id.clone(),
                vertex: edge.start()?.clone(),
                center,
                radius,
                reference_point: cadmpeg_ir::math::Point3::new(
                    center.x - ref_direction.x * radius,
                    center.y - ref_direction.y * radius,
                    center.z - ref_direction.z * radius,
                ),
            })
        };
        if let (Some(end_a), Some(end_b)) = (seam_end(ea), seam_end(eb)) {
            candidates.push(SeamCandidate {
                face: face.id.clone(),
                loops: [a.id.clone(), b.id.clone()],
                circles: [ca.id.clone(), cb.id.clone()],
                ends: [end_a, end_b],
                axis: *cylinder_surface.frame().axis().as_raw(),
            });
        }
    }

    let mut vertex_edges = HashMap::<VertexId, Vec<EdgeId>>::new();
    for edge in &out.edges {
        if let Some(ends) = &edge.ends {
            for vertex in [&ends.start, &ends.end] {
                vertex_edges
                    .entry(vertex.clone())
                    .or_default()
                    .push(edge.id.clone());
            }
        }
    }
    let mut point_indices = HashMap::new();
    for (index, point) in out.points.iter().enumerate() {
        point_indices.entry(&point.id).or_insert(index);
    }
    let mut vertex_points = HashMap::<VertexId, usize>::new();
    for vertex in &out.vertices {
        if let Some(&index) = point_indices.get(&vertex.point) {
            vertex_points.entry(vertex.id.clone()).or_insert(index);
        }
    }
    let mut removed = HashSet::new();
    let mut coedge_indices = HashMap::new();
    for (index, coedge) in out.coedges.iter().enumerate() {
        let id = coedge.id.clone();
        coedge_indices.insert(id, index);
    }
    for candidate in candidates {
        let vertex_position = |vertex_id: &VertexId| {
            vertex_points
                .get(vertex_id)
                .map(|&index| out.points[index].position().get())
        };
        let stored = |vertex_id: &VertexId| {
            vertex_points.get(vertex_id).is_some_and(|&index| {
                position_is_stored(annotations.annotations(), &out.points[index].id)
            })
        };
        let Some((seam, kept)) = seam_endpoints(&candidate, &vertex_edges, vertex_position, stored)
        else {
            continue;
        };
        let SeamCandidate {
            face: face_id,
            loops: [loop_a, loop_b],
            circles: [circle_a, circle_b],
            ends: [end_a, end_b],
            ..
        } = candidate;
        let (vertex_a, vertex_b) = (end_a.vertex, end_b.vertex);
        let [pa, pb] = seam;
        for ((vertex_id, position), kept) in
            [(&vertex_a, pa), (&vertex_b, pb)].into_iter().zip(kept)
        {
            if kept {
                continue;
            }
            if let Some(&index) = vertex_points.get(vertex_id) {
                out.points[index].set_position(
                    cadmpeg_ir::units::FinitePoint3::new(position).ok_or_else(|| {
                        cadmpeg_core::CodecError::Malformed(Point::NON_FINITE_POSITION.into())
                    })?,
                );
            }
        }
        let direction = cadmpeg_ir::math::Vector3::new(pb.x - pa.x, pb.y - pa.y, pb.z - pa.z);
        let norm = direction.norm();
        if norm == 0.0 {
            continue;
        }
        let direction = cadmpeg_ir::math::Vector3::new(
            direction.x / norm,
            direction.y / norm,
            direction.z / norm,
        );
        let suffix = cadmpeg_ir::identity_key!("seam:").then(face_id.key());
        let curve_id = CurveId::compose(
            &cadmpeg_ir::identity_namespace!("sldprt", "brep", "curve"),
            suffix.clone(),
        );
        let edge_id = EdgeId::compose(
            &cadmpeg_ir::identity_namespace!("sldprt", "brep", "edge"),
            suffix.clone(),
        );
        let coedge_namespace = cadmpeg_ir::identity_namespace!("sldprt", "brep", "coedge");
        let seam_a = CoedgeId::compose(&coedge_namespace, suffix.clone().colon(0_u32));
        let seam_b = CoedgeId::compose(&coedge_namespace, suffix.colon(1_u32));
        for key in [
            AnnotationKey::from(&curve_id),
            AnnotationKey::from(&edge_id),
            AnnotationKey::from(&seam_a),
            AnnotationKey::from(&seam_b),
        ] {
            annotations.exactness(key, Exactness::Derived);
        }
        admit_brep_entity(ctx)?;
        out.curves.push(Curve {
            parameter_range: None,
            id: curve_id.clone(),
            source_object: None,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                match cadmpeg_ir::geometry::analytic::LineCurve::try_new(pa, direction) {
                    Ok(payload) => payload,
                    Err(_) => continue,
                },
            )),
        });
        for vertex in [&vertex_a, &vertex_b] {
            vertex_edges
                .entry(vertex.clone())
                .or_default()
                .push(edge_id.clone());
        }
        admit_brep_entity(ctx)?;
        out.edges.push(Edge {
            id: edge_id.clone(),
            carrier: cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id), Some([0.0, norm]))
                .map_err(cadmpeg_core::CodecError::malformed)?,
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(vertex_a, vertex_b)),
            tolerance: None,
        });
        coedge_indices.insert(seam_a.clone(), out.coedges.len());
        admit_brep_entity(ctx)?;
        out.coedges.push(Coedge {
            id: seam_a.clone(),
            owner_loop: loop_a.clone(),
            edge: edge_id.clone(),
            radial_next: seam_b.clone(),
            sense: Sense::Forward,
            use_curve: None,
            pcurves: Vec::new(),
        });
        coedge_indices.insert(seam_b.clone(), out.coedges.len());
        admit_brep_entity(ctx)?;
        out.coedges.push(Coedge {
            id: seam_b.clone(),
            owner_loop: loop_a.clone(),
            edge: edge_id,
            radial_next: seam_a.clone(),
            sense: Sense::Reversed,
            use_curve: None,
            pcurves: Vec::new(),
        });
        let ring_ids = [circle_a.clone(), seam_a, circle_b.clone(), seam_b];
        let mut ring_members = Vec::new();
        for id in &ring_ids {
            ring_members.push(id.clone());
        }
        let ring =
            cadmpeg_ir::topology::LoopRing::new(ring_members, Vec::new()).map_err(|error| {
                cadmpeg_core::CodecError::malformed(format_args!(
                    "generated periodic seam ring is invalid: {error}"
                ))
            })?;
        for id in &ring_ids {
            if let Some(coedge_index) = coedge_indices.get(id) {
                out.coedges[*coedge_index].owner_loop = loop_a.clone();
            }
        }
        if let Some(lp) = out.loops.iter_mut().find(|lp| lp.id == loop_a) {
            lp.boundary = cadmpeg_ir::topology::LoopBoundary::Ring(ring);
        }
        if let Some(face) = out.faces.iter_mut().find(|face| face.id == face_id) {
            face.loops = cadmpeg_ir::topology::FaceLoops::unspecified(ctx.alloc_filled(
                1,
                loop_a,
                "bind Parasolid cylinder seam loop",
            )?);
        }
        removed.insert(loop_b);
    }
    out.loops.retain(|lp| !removed.contains(&lp.id));
    Ok(())
}

pub(super) fn synthesize_sphere_seams(
    ctx: &DecodeContext<'_>,
    out: &mut Brep,
    annotations: &mut AnnotationBuilder,
) -> Result<(), cadmpeg_core::CodecError> {
    if !has_sphere_surface(&out.surfaces) {
        return Ok(());
    }
    let surface_geometry = out
        .surfaces
        .iter()
        .map(|surface| (&surface.id, &surface.geometry))
        .collect::<std::collections::HashMap<_, _>>();
    let loop_coedges = out
        .loops
        .iter()
        .map(|lp| (&lp.id, lp.coedges()))
        .collect::<std::collections::HashMap<_, _>>();
    let coedge_edges = out
        .coedges
        .iter()
        .map(|coedge| (&coedge.id, &coedge.edge))
        .collect::<std::collections::HashMap<_, _>>();
    let edge_indices = out
        .edges
        .iter()
        .enumerate()
        .map(|(index, edge)| (&edge.id, index))
        .collect::<std::collections::HashMap<_, _>>();
    let curve_geometry = out
        .curves
        .iter()
        .map(|curve| (&curve.id, &curve.geometry))
        .collect::<std::collections::HashMap<_, _>>();
    let vertex_points = vertex_positions(&out.vertices, &out.points);
    let mut existing = Vec::new();
    for face in &out.faces {
        let Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface))) =
            surface_geometry.get(&face.surface).copied()
        else {
            continue;
        };
        let center = sphere_surface.center().get();
        let axis = sphere_surface.frame().axis().as_raw();
        let radius = sphere_surface.radius().get();
        let Some(mut face_loops) = face.loops.boundary().map(FaceBoundary::iter) else {
            continue;
        };
        let (Some(loop_id), None) = (face_loops.next(), face_loops.next()) else {
            continue;
        };
        let Some(coedge_ids) = loop_coedges.get(loop_id).copied() else {
            continue;
        };
        if coedge_ids.len() != 4 {
            continue;
        }
        let mut seam_edges = Vec::new();
        for coedge in coedge_ids {
            if let Some(index) = coedge_edges
                .get(coedge)
                .and_then(|edge| edge_indices.get(*edge))
            {
                if out.edges[*index].curve().is_none() {
                    seam_edges.push(*index);
                }
            }
        }
        let circle_count = coedge_ids
            .iter()
            .filter_map(|coedge| coedge_edges.get(coedge).copied())
            .filter_map(|edge| edge_indices.get(edge).copied())
            .filter(|index| {
                out.edges[*index]
                    .curve()
                    .and_then(|curve| curve_geometry.get(curve))
                    .is_some_and(|geometry| {
                        matches!(
                            geometry,
                            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
                        )
                    })
            })
            .count();
        if let [edge_index] = seam_edges.as_slice() {
            if circle_count != 3 {
                continue;
            }
            let north = cadmpeg_ir::math::Point3::new(
                center.x + radius * axis.x,
                center.y + radius * axis.y,
                center.z + radius * axis.z,
            );
            // The analytic sphere axis fixes the seam pole. An existing
            // endpoint is a topology carrier, not a pole selector; choosing
            // the nearer pole lets a stale or reversed endpoint change the
            // sphere parameterization.
            let point = north;
            existing.push((*edge_index, point));
        }
    }
    for (edge_index, point) in existing {
        let Ok(degenerate) = cadmpeg_ir::geometry::analytic::DegenerateCurve::try_new(point) else {
            continue;
        };

        for vertex_id in out.edges[edge_index].vertices() {
            let Some(point_id) = out
                .vertices
                .iter()
                .find(|vertex| &vertex.id == vertex_id)
                .map(|vertex| &vertex.point)
            else {
                continue;
            };
            if let Some(vertex_point) = out.points.iter_mut().find(|item| item.id == *point_id) {
                vertex_point.set_position(degenerate.point());
            }
        }
        let curve_id = CurveId::compose(
            &cadmpeg_ir::identity_namespace!("sldprt", "brep", "curve"),
            cadmpeg_ir::identity_key!("sphere-seam:").then(out.edges[edge_index].id.key()),
        );
        annotations.exactness(&curve_id, Exactness::Derived);
        admit_brep_entity(ctx)?;
        out.curves.push(Curve {
            parameter_range: None,
            id: curve_id.clone(),
            source_object: None,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(degenerate)),
        });
        out.edges[edge_index]
            .set_curve(Some(curve_id))
            .map_err(cadmpeg_core::CodecError::malformed)?;
    }

    let surfaces = out
        .surfaces
        .iter()
        .map(|surface| (&surface.id, surface))
        .collect::<std::collections::HashMap<_, _>>();
    let loops = out
        .loops
        .iter()
        .map(|lp| (&lp.id, lp))
        .collect::<std::collections::HashMap<_, _>>();
    let coedges = out
        .coedges
        .iter()
        .map(|coedge| (&coedge.id, coedge))
        .collect::<std::collections::HashMap<_, _>>();
    let edges = out
        .edges
        .iter()
        .map(|edge| (&edge.id, edge))
        .collect::<std::collections::HashMap<_, _>>();
    let curves = out
        .curves
        .iter()
        .map(|curve| (&curve.id, curve))
        .collect::<std::collections::HashMap<_, _>>();
    let mut candidates = Vec::new();
    for (face_index, face) in out.faces.iter().enumerate() {
        let Some(surface) = surfaces.get(&face.surface) else {
            continue;
        };
        let Some(SolvedSurfaceGeometry::Sphere(sphere_surface)) = surface.geometry.solved() else {
            continue;
        };
        let center = sphere_surface.center().get();
        let radius = sphere_surface.radius().get();
        let Some(lp) = face
            .loops
            .boundary()
            .filter(|loops| loops.len() == 1)
            .and_then(|face_loops| face_loops.iter().next())
            .and_then(|id| loops.get(id))
        else {
            continue;
        };
        if lp.coedges().len() != 3 {
            continue;
        }
        let all_circles = lp.coedges().iter().all(|id| {
            coedges
                .get(id)
                .and_then(|coedge| edges.get(&coedge.edge))
                .and_then(|edge| edge.curve())
                .is_some_and(|curve_id| {
                    curves.get(curve_id).is_some_and(|curve| {
                        matches!(
                            curve.geometry,
                            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
                        )
                    })
                })
        });
        let Some(SolvedSurfaceGeometry::Sphere(sphere_surface)) = surface.geometry.solved() else {
            continue;
        };
        let axis = *sphere_surface.frame().axis().as_raw();
        if all_circles {
            let seam_point = cadmpeg_ir::math::Point3::new(
                center.x + radius * axis.x,
                center.y + radius * axis.y,
                center.z + radius * axis.z,
            );
            let pole_candidates = lp
                .coedges()
                .iter()
                .filter_map(|id| coedges.get(id))
                .filter_map(|coedge| edges.get(&coedge.edge))
                .flat_map(|edge| edge.vertices())
                .filter(|vertex| {
                    vertex_points.get(vertex).is_some_and(|point| {
                        let dx = point.x - seam_point.x;
                        let dy = point.y - seam_point.y;
                        let dz = point.z - seam_point.z;
                        dx * dx + dy * dy + dz * dz <= EPS_POINT_DISTANCE
                    })
                });
            let mut pole_vertices = Vec::new();
            for vertex in pole_candidates {
                pole_vertices.push(vertex);
            }
            pole_vertices.sort_by(|left, right| left.as_str().cmp(right.as_str()));
            pole_vertices.dedup();
            let mut ring = Vec::new();
            for id in lp.coedges() {
                ring.push(id.clone());
            }
            candidates.push((
                face_index,
                face.id.clone(),
                lp.id.clone(),
                ring,
                seam_point,
                pole_vertices.first().copied().cloned(),
            ));
        }
    }
    let mut coedge_indices = HashMap::new();
    for (index, coedge) in out.coedges.iter().enumerate() {
        let id = coedge.id.clone();
        coedge_indices.insert(id, index);
    }
    for (face_index, _face, loop_id, mut ring, seam_point, pole_vertex) in candidates {
        let Ok(degenerate) = cadmpeg_ir::geometry::analytic::DegenerateCurve::try_new(seam_point)
        else {
            continue;
        };
        let Ok(pcurve) = cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            cadmpeg_ir::math::Point2::new(0.0, std::f64::consts::FRAC_PI_2),
            cadmpeg_ir::math::Point2::new(1.0, 0.0),
        ) else {
            continue;
        };

        let seam_face_key = cadmpeg_ir::identity_key!("sphere-seam-face:").then(face_index);
        let curve_id = CurveId::compose(
            &cadmpeg_ir::identity_namespace!("sldprt", "brep", "curve"),
            seam_face_key.clone(),
        );
        let edge_id = EdgeId::compose(
            &cadmpeg_ir::identity_namespace!("sldprt", "brep", "edge"),
            seam_face_key.clone(),
        );
        let coedge_id = CoedgeId::compose(
            &cadmpeg_ir::identity_namespace!("sldprt", "brep", "coedge"),
            seam_face_key.clone(),
        );
        let pcurve_id = PcurveId::compose(&pcurve_namespace(), seam_face_key.clone());
        let pole_vertex = match pole_vertex {
            Some(vertex) => vertex,
            None => {
                let point_id = PointId::compose(
                    &cadmpeg_ir::identity_namespace!("sldprt", "brep", "point"),
                    seam_face_key.clone(),
                );
                let vertex_id = VertexId::compose(
                    &cadmpeg_ir::identity_namespace!("sldprt", "brep", "vertex"),
                    seam_face_key.clone(),
                );
                for key in [
                    AnnotationKey::from(&point_id),
                    AnnotationKey::from(&vertex_id),
                ] {
                    annotations.exactness(key, Exactness::Derived);
                }
                admit_brep_entity(ctx)?;
                out.points
                    .push(Point::new(point_id.clone(), degenerate.point(), None));
                admit_brep_entity(ctx)?;
                out.vertices.push(Vertex {
                    id: vertex_id.clone(),
                    point: point_id,
                    tolerance: None,
                });
                vertex_id
            }
        };
        // The seam follows the coedge that ends at the pole.
        let after_pole = ring
            .iter()
            .position(|id| {
                coedge_indices
                    .get(id)
                    .and_then(|&index| out.coedges.get(index))
                    .and_then(|coedge| {
                        let edge = out.edges.iter().find(|edge| edge.id == coedge.edge)?;
                        Some(match coedge.sense {
                            Sense::Forward => edge.end() == Some(&pole_vertex),
                            Sense::Reversed => edge.start() == Some(&pole_vertex),
                        })
                    })
                    .unwrap_or(false)
            })
            .map_or(ring.len(), |index| index + 1);
        for key in [
            AnnotationKey::from(&curve_id),
            AnnotationKey::from(&edge_id),
            AnnotationKey::from(&coedge_id),
            AnnotationKey::from(&pcurve_id),
        ] {
            annotations.exactness(key, Exactness::Derived);
        }
        admit_brep_entity(ctx)?;
        out.curves.push(Curve {
            parameter_range: None,
            id: curve_id.clone(),
            source_object: None,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(degenerate)),
        });
        admit_brep_entity(ctx)?;
        out.edges.push(Edge {
            id: edge_id.clone(),
            carrier: cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(curve_id)),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                pole_vertex.clone(),
                pole_vertex,
            )),
            tolerance: None,
        });
        let Some(full_turn) = cadmpeg_ir::units::FiniteVector::new([0.0, std::f64::consts::TAU])
        else {
            continue;
        };
        admit_brep_entity(ctx)?;
        out.pcurves.push(Pcurve {
            id: pcurve_id.clone(),
            geometry: PcurveGeometry::Line(pcurve),
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                None,
                Some(full_turn),
                None,
            ),
        });
        ring.insert(after_pole, coedge_id.clone());
        coedge_indices.insert(coedge_id.clone(), out.coedges.len());
        let pcurve_uses = vec![cadmpeg_ir::topology::PcurveUse {
            pcurve: pcurve_id,
            isoparametric: None,
            parameter_range: Some(
                cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::new([
                    0.0,
                    std::f64::consts::TAU,
                ])
                .map_err(cadmpeg_core::CodecError::malformed)?,
            ),
        }];
        admit_brep_entity(ctx)?;
        out.coedges.push(Coedge {
            id: coedge_id.clone(),
            owner_loop: loop_id.clone(),
            edge: edge_id,
            radial_next: coedge_id.clone(),
            sense: Sense::Forward,
            use_curve: None,
            pcurves: pcurve_uses,
        });
        let ring = cadmpeg_ir::topology::LoopRing::new(ring, Vec::new()).map_err(|error| {
            cadmpeg_core::CodecError::malformed(format_args!(
                "generated sphere seam ring is invalid: {error}"
            ))
        })?;
        if let Some(lp) = out.loops.iter_mut().find(|lp| lp.id == loop_id) {
            lp.boundary = cadmpeg_ir::topology::LoopBoundary::Ring(ring);
        }
    }
    Ok(())
}
