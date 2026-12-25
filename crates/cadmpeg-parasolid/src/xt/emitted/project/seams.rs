// SPDX-License-Identifier: Apache-2.0
//! The derived periodic and sphere seam synthesis.

use super::{
    mint, BrepArenas, CodecError, CoedgeId, Curve, CurveGeometry, CurveId, DecodeContext, Edge,
    EdgeAdmission, EdgeId, EmittedProjectionHost, Exactness, FaceId, FaceLoops, FinitePoint3,
    HashMap, IdentityCandidate, IrCoedge, IrLoopBoundary, LoopId, Pcurve, PcurveGeometry, Point,
    PointId, ProjectedBrep, ProjectedSink, Sense, SolvedCurveGeometry, SolvedSurfaceGeometry,
    StreamHandle, SurfaceGeometry, Vertex, VertexId, XtIdentityKind, XtProjectionSite, XtScopeRole,
};

use cadmpeg_ir::geometry::periods::pole_travel;
use cadmpeg_ir::geometry::revolved::{RevolvedForm, RevolvedProfile};
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::band_seam::BandSeam;

/// One write the host applies for a synthesized seam, in emission order.
#[derive(Debug)]
pub enum SeamStep {
    /// Move one existing point to the seam position.
    Point {
        /// The point to move.
        id: PointId,
        /// The new position.
        position: FinitePoint3,
    },
    /// Write one record's provenance note and derived exactness.
    Note {
        /// The record identity.
        id: cadmpeg_ir::annotations::AnnotationKey,
        /// The provenance label.
        tag: &'static str,
    },
    /// Charge one admitted B-rep entity.
    Admit,
    /// Push one curve record.
    Curve(Curve),
    /// Push one edge record.
    Edge(Edge),
    /// Push one coedge record.
    Coedge(IrCoedge),
    /// Push one pcurve record.
    Pcurve(Pcurve),
    /// Push one point record.
    NewPoint(Point),
    /// Push one vertex record.
    Vertex(Vertex),
    /// Replace one edge's stored curve.
    EdgeCurve {
        /// The edge to rewrite.
        edge: EdgeId,
        /// The curve it now carries.
        curve: CurveId,
    },
    /// Rewrite one coedge's owner loop.
    CoedgeOwner {
        /// The coedge to rewrite.
        coedge: CoedgeId,
        /// Its loop.
        loop_id: LoopId,
    },
    /// Rewrite one loop's boundary.
    LoopBoundary {
        /// The loop to rewrite.
        loop_id: LoopId,
        /// Its new boundary.
        boundary: IrLoopBoundary,
    },
    /// Rewrite one face's loop list.
    FaceLoops {
        /// The face to rewrite.
        face: FaceId,
        /// Its loops.
        loops: Vec<LoopId>,
    },
    /// Join one loop into another loop of its face.
    JoinLoop {
        /// The loop that ends.
        joined: LoopId,
        /// The loop that holds its coedges.
        into: LoopId,
    },
}

/// Each loop a seam joined into another loop of its face, with that loop.
pub type JoinedLoops = HashMap<LoopId, LoopId>;

/// The in-place model rewrites one seam synthesis returns for the host.
#[derive(Debug, Default)]
pub struct SeamRewrites {
    /// Points the synthesis moves to the seam position.
    pub(crate) points: Vec<(PointId, FinitePoint3)>,
    /// Edges whose stored curve the synthesis replaces.
    pub(crate) edge_curves: Vec<(EdgeId, CurveId)>,
    /// Coedges whose owner loop the synthesis rewrites.
    pub(crate) coedge_owners: Vec<(CoedgeId, LoopId)>,
    /// Loops whose boundary the synthesis rewrites.
    pub(crate) loop_boundaries: Vec<(LoopId, IrLoopBoundary)>,
    /// Faces whose loop list the synthesis rewrites.
    pub(crate) face_loops: Vec<(FaceId, Vec<LoopId>)>,
    /// Loops the synthesis joins into another loop, each with that loop.
    pub(crate) joined_loops: JoinedLoops,
}

/// Apply one seam synthesis's existing-record rewrites to a staged B-rep, and
/// return the loops that the B-rep no longer holds.
///
/// # Errors
///
/// Returns [`CodecError::Malformed`] when a replaced edge curve does not admit.
pub fn apply_seam_rewrites(
    brep: &mut ProjectedBrep,
    rewrites: SeamRewrites,
) -> Result<JoinedLoops, CodecError> {
    let mut points: HashMap<_, _> = rewrites.points.into_iter().collect();
    for record in &mut brep.points {
        if let Some(position) = points.remove(&record.id) {
            record.set_position(position);
        }
    }
    let mut edge_curves: HashMap<_, _> = rewrites.edge_curves.into_iter().collect();
    for record in &mut brep.edges {
        if let Some(curve) = edge_curves.remove(&record.id) {
            record
                .set_curve(Some(curve))
                .map_err(CodecError::malformed)?;
        }
    }
    let mut coedge_owners: HashMap<_, _> = rewrites.coedge_owners.into_iter().collect();
    for record in &mut brep.coedges {
        if let Some(owner) = coedge_owners.remove(&record.id) {
            record.owner_loop = owner;
        }
    }
    let mut loop_boundaries: HashMap<_, _> = rewrites.loop_boundaries.into_iter().collect();
    for record in &mut brep.loops {
        if let Some(boundary) = loop_boundaries.remove(&record.id) {
            record.boundary = boundary;
        }
    }
    let mut face_loops: HashMap<_, _> = rewrites.face_loops.into_iter().collect();
    for record in &mut brep.faces {
        if let Some(loops) = face_loops.remove(&record.id) {
            record.loops = FaceLoops::unspecified(loops);
        }
    }
    let joined = rewrites.joined_loops;
    brep.loops.retain(|lp| !joined.contains_key(&lp.id));
    Ok(joined)
}

/// Apply one seam synthesis's steps through `sink`.
///
/// The record pushes, annotations, exactness marks, and admission charges run
/// in step order; the steps that rewrite existing records are returned for the
/// host to apply in place.
///
/// # Errors
///
/// Propagates the host's admission refusal.
pub fn apply_seam_steps(
    sink: &mut ProjectedSink<'_>,
    stream: &StreamHandle,
    host: &mut dyn EdgeAdmission,
    steps: Vec<SeamStep>,
) -> Result<SeamRewrites, CodecError> {
    let mut rewrites = SeamRewrites::default();
    for step in steps {
        match step {
            SeamStep::Point { id, position } => rewrites.points.push((id, position)),
            SeamStep::Note { id, tag } => {
                sink.annotations.note(&id, stream, 0, Some(tag));
                sink.annotations.exactness(&id, Exactness::Derived);
            }
            SeamStep::Admit => host.admit_entity()?,
            SeamStep::Curve(record) => sink.brep.curves.push(record),
            SeamStep::Edge(record) => sink.brep.edges.push(record),
            SeamStep::Coedge(record) => sink.brep.coedges.push(record),
            SeamStep::Pcurve(record) => sink.brep.pcurves.push(record),
            SeamStep::NewPoint(record) => sink.brep.points.push(record),
            SeamStep::Vertex(record) => sink.brep.vertices.push(record),
            SeamStep::EdgeCurve { edge, curve } => rewrites.edge_curves.push((edge, curve)),
            SeamStep::CoedgeOwner { coedge, loop_id } => {
                rewrites.coedge_owners.push((coedge, loop_id));
            }
            SeamStep::LoopBoundary { loop_id, boundary } => {
                rewrites.loop_boundaries.push((loop_id, boundary));
            }
            SeamStep::FaceLoops { face, loops } => rewrites.face_loops.push((face, loops)),
            SeamStep::JoinLoop { joined, into } => {
                rewrites.joined_loops.insert(joined, into);
            }
        }
    }
    Ok(rewrites)
}

/// The inputs of the band-seam synthesis.
#[derive(Clone, Copy)]
pub struct BandSeamInputs<'a> {
    /// The host policy that names the scope and kind text.
    pub policy: &'a dyn EmittedProjectionHost,
    /// The scope role the host mints under.
    pub scope_role: XtScopeRole,
    /// The identity key prefix of a seam, as `<prefix><face key>`.
    pub key_prefix: &'static str,
    /// The provenance label the seam records share.
    pub label: &'static str,
    /// The operation named when the face's loop list allocates.
    pub loop_operation: &'static str,
}

/// The band seam records one synthesis stages, in application order.
#[derive(Debug, Default)]
pub struct BandSeams {
    /// The writes to apply.
    pub steps: Vec<SeamStep>,
}

/// Synthesize the periodic seam that closes each two-ring cylinder or cone
/// face.
///
/// A face on a cylinder or on one nappe of a circular cone, with two
/// one-coedge rings whose edges are closed circles that run opposite ways
/// about its axis, gets a seam line between the two seam points, two opposed
/// coedges, and one four-coedge ring; its second loop is dropped. Rings that
/// run the same way bound no band, and the face keeps them.
///
/// # Errors
///
/// Returns [`CodecError::Malformed`] when a generated carrier, ring, or face
/// loop does not admit, and propagates the face-loop allocation refusal.
pub fn synthesize_band_seams(
    ctx: &DecodeContext<'_>,
    arenas: BrepArenas<'_>,
    inputs: BandSeamInputs<'_>,
) -> Result<BandSeams, CodecError> {
    let BrepArenas {
        faces,
        surfaces,
        loops,
        coedges,
        edges,
        curves,
        points,
        vertices,
        ..
    } = arenas;
    let mut edge_uses: HashMap<&VertexId, usize> = HashMap::new();
    for edge in edges {
        let Some(ends) = &edge.ends else {
            continue;
        };
        *edge_uses.entry(&ends.start).or_default() += 1;
        if ends.end != ends.start {
            *edge_uses.entry(&ends.end).or_default() += 1;
        }
    }
    let vertex_point_ids: HashMap<_, _> =
        vertices.iter().rev().map(|v| (&v.id, &v.point)).collect();
    let point_positions = points
        .iter()
        .map(|point| (&point.id, point.position().get()))
        .collect::<HashMap<_, _>>();
    let vertex_positions = vertices
        .iter()
        .filter_map(|vertex| Some((&vertex.id, *point_positions.get(&vertex.point)?)))
        .collect::<HashMap<_, _>>();
    let surfaces = surfaces
        .iter()
        .map(|surface| (&surface.id, surface))
        .collect::<HashMap<_, _>>();
    let loops = loops
        .iter()
        .map(|lp| (&lp.id, lp))
        .collect::<HashMap<_, _>>();
    let coedges = coedges
        .iter()
        .map(|coedge| (&coedge.id, coedge))
        .collect::<HashMap<_, _>>();
    let edges = edges
        .iter()
        .map(|edge| (&edge.id, edge))
        .collect::<HashMap<_, _>>();
    let curves = curves
        .iter()
        .map(|curve| (&curve.id, curve))
        .collect::<HashMap<_, _>>();
    let mut candidates = Vec::new();
    let mut rings = Vec::new();
    for face in faces {
        let Some(surface) = surfaces.get(&face.surface) else {
            continue;
        };
        let Some(form) = surface.geometry.solved().and_then(RevolvedForm::of) else {
            continue;
        };
        let RevolvedProfile::Ruled { ratio: 1.0, .. } = form.profile else {
            continue;
        };
        if face.loops.stated().count() != 2 {
            continue;
        }
        let mut members = face.loops.stated();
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
        let (Some(start_a), Some(start_b)) = (ea.start(), eb.start()) else {
            continue;
        };
        let ring_circle = |edge: &Edge, sense: Sense| {
            if edge.start() != edge.end() {
                return None;
            }
            let curve = curves.get(edge.curve()?)?;
            let Some(SolvedCurveGeometry::Circle(circle)) = curve.geometry.solved() else {
                return None;
            };
            let center = circle.center().get();
            let turn = circle.frame().axis().as_raw().dot(form.z);
            let turn = if sense == Sense::Forward { turn } else { -turn };
            let section = form.radius_at(center.vector_from(form.origin).dot(form.z));
            Some(((center, circle.radius().get()), turn, section))
        };
        let (Some((circle_a, turn_a, section_a)), Some((circle_b, turn_b, section_b))) =
            (ring_circle(ea, ca.sense), ring_circle(eb, cb.sense))
        else {
            continue;
        };
        if turn_a * turn_b >= 0.0 || section_a * section_b <= 0.0 {
            continue;
        }
        let pinned = |edge: &Edge| {
            (edge
                .start()
                .and_then(|vertex| edge_uses.get(vertex))
                .copied()
                .unwrap_or(0)
                > 1)
            .then(|| {
                edge.start()
                    .and_then(|vertex| vertex_positions.get(vertex))
                    .copied()
            })
            .flatten()
        };
        rings.push(SeamRings {
            vertices: [start_a.clone(), start_b.clone()],
            circles: [circle_a, circle_b],
            stored: [pinned(ea), pinned(eb)],
            axis: form.z,
            reference: form.x,
        });
        candidates.push((
            face.id.clone(),
            a.id.clone(),
            b.id.clone(),
            ca.id.clone(),
            cb.id.clone(),
        ));
    }

    let mut seams = BandSeams::default();
    let mut moved = std::collections::HashSet::new();
    let placed = place_ring_seams(&rings);
    for ((face_id, loop_a, loop_b, circle_a, circle_b), (ring, seam)) in
        candidates.into_iter().zip(rings.iter().zip(placed))
    {
        let Some([pa, pb]) = seam else {
            continue;
        };
        let [vertex_a, vertex_b] = ring.vertices.clone();
        let [stored_a, stored_b] = ring.stored.map(|stored| stored.is_some());
        for (vertex_id, position, pinned) in [(&vertex_a, pa, stored_a), (&vertex_b, pb, stored_b)]
        {
            if pinned || !moved.insert(vertex_id.clone()) {
                continue;
            }
            let Some(&point_id) = vertex_point_ids.get(vertex_id) else {
                continue;
            };
            seams.steps.push(SeamStep::Point {
                id: point_id.clone(),
                position: cadmpeg_ir::units::FinitePoint3::new(position)
                    .ok_or_else(|| CodecError::Malformed(Point::NON_FINITE_POSITION.into()))?,
            });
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
        let suffix = format!("{}{}", inputs.key_prefix, face_id.key());
        let curve_id: CurveId = mint(
            inputs.policy,
            inputs.scope_role,
            XtIdentityKind::Curve,
            XtProjectionSite::Curve,
            &IdentityCandidate {
                composite: Some(&suffix),
                ..IdentityCandidate::default()
            },
        )?;
        let edge_id: EdgeId = mint(
            inputs.policy,
            inputs.scope_role,
            XtIdentityKind::Edge,
            XtProjectionSite::Edge,
            &IdentityCandidate {
                composite: Some(&suffix),
                ..IdentityCandidate::default()
            },
        )?;
        let seam_a_key = format!("{suffix}:0");
        let seam_a: CoedgeId = mint(
            inputs.policy,
            inputs.scope_role,
            XtIdentityKind::Coedge,
            XtProjectionSite::Coedge,
            &IdentityCandidate {
                composite: Some(&seam_a_key),
                ..IdentityCandidate::default()
            },
        )?;
        let seam_b_key = format!("{suffix}:1");
        let seam_b: CoedgeId = mint(
            inputs.policy,
            inputs.scope_role,
            XtIdentityKind::Coedge,
            XtProjectionSite::Coedge,
            &IdentityCandidate {
                composite: Some(&seam_b_key),
                ..IdentityCandidate::default()
            },
        )?;
        for id in [
            cadmpeg_ir::annotations::AnnotationKey::from(&curve_id),
            cadmpeg_ir::annotations::AnnotationKey::from(&edge_id),
            cadmpeg_ir::annotations::AnnotationKey::from(&seam_a),
            cadmpeg_ir::annotations::AnnotationKey::from(&seam_b),
        ] {
            seams.steps.push(SeamStep::Note {
                id,
                tag: inputs.label,
            });
        }
        seams.steps.push(SeamStep::Admit);
        seams.steps.push(SeamStep::Curve(Curve {
            parameter_range: None,
            id: curve_id.clone(),
            source_object: None,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                match cadmpeg_ir::geometry::analytic::LineCurve::try_new(pa, direction) {
                    Ok(payload) => payload,
                    Err(_) => continue,
                },
            )),
        }));
        let edge = Edge {
            id: edge_id,
            carrier: cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id), Some([0.0, norm]))
                .map_err(CodecError::malformed)?,
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(vertex_a, vertex_b)),
            tolerance: None,
        };
        let BandSeam {
            edge,
            coedges: [seam_a, seam_b],
            ring,
        } = BandSeam::new(&loop_a, [&circle_a, &circle_b], edge, [seam_a, seam_b]).map_err(
            |error| {
                CodecError::malformed(format_args!(
                    "generated periodic seam ring is invalid: {error}"
                ))
            },
        )?;
        seams.steps.push(SeamStep::Admit);
        seams.steps.push(SeamStep::Edge(edge));
        seams.steps.push(SeamStep::Admit);
        seams.steps.push(SeamStep::Coedge(seam_a));
        seams.steps.push(SeamStep::Admit);
        seams.steps.push(SeamStep::Coedge(seam_b));
        for id in ring.coedges() {
            seams.steps.push(SeamStep::CoedgeOwner {
                coedge: id.clone(),
                loop_id: loop_a.clone(),
            });
        }
        seams.steps.push(SeamStep::LoopBoundary {
            loop_id: loop_a.clone(),
            boundary: IrLoopBoundary::Ring(ring),
        });
        seams.steps.push(SeamStep::FaceLoops {
            face: face_id.clone(),
            loops: ctx.alloc_filled(1, loop_a.clone(), inputs.loop_operation)?,
        });
        seams.steps.push(SeamStep::JoinLoop {
            joined: loop_b,
            into: loop_a,
        });
    }
    Ok(seams)
}

/// The rings of a two-ring face that its seam joins.
struct SeamRings<K> {
    /// The vertex of each ring.
    vertices: [K; 2],
    /// The center and radius of each ring circle.
    circles: [(cadmpeg_ir::math::Point3, f64); 2],
    /// The position of each ring vertex that another edge also bounds.
    stored: [Option<cadmpeg_ir::math::Point3>; 2],
    /// The surface axis.
    axis: cadmpeg_ir::math::Vector3,
    /// The surface reference direction.
    reference: cadmpeg_ir::math::Vector3,
}

/// The seam points of each face of `faces`, in the same order.
///
/// Faces that share a ring vertex share the position of that vertex. A face
/// takes its seam after a face that shares a ring vertex with it, and its
/// seam runs through the position that this face gave the vertex. A face
/// with no such vertex starts with a face that has a stored ring vertex, or
/// else with the first face.
fn place_ring_seams<K: Eq + std::hash::Hash>(
    faces: &[SeamRings<K>],
) -> Vec<Option<[cadmpeg_ir::math::Point3; 2]>> {
    let mut sharing = HashMap::<&K, Vec<usize>>::new();
    for (index, face) in faces.iter().enumerate() {
        for vertex in &face.vertices {
            sharing.entry(vertex).or_default().push(index);
        }
    }
    let mut placed = HashMap::<&K, cadmpeg_ir::math::Point3>::new();
    let mut seams = vec![None; faces.len()];
    let mut queued = vec![false; faces.len()];
    let mut queue = std::collections::VecDeque::new();
    let stored_first = faces
        .iter()
        .enumerate()
        .filter(|(_, face)| face.stored.iter().any(Option::is_some))
        .map(|(index, _)| index)
        .chain(0..faces.len());
    for first in stored_first {
        if queued[first] {
            continue;
        }
        queued[first] = true;
        queue.push_back(first);
        while let Some(index) = queue.pop_front() {
            let face = &faces[index];
            let pinned = [0, 1].map(|slot| {
                face.stored[slot].or_else(|| placed.get(&face.vertices[slot]).copied())
            });
            let seam = ring_seam_points(face.circles, pinned, face.axis, face.reference);
            if let Some(points) = seam {
                for (vertex, point) in face.vertices.iter().zip(points) {
                    placed.entry(vertex).or_insert(point);
                }
            }
            seams[index] = seam;
            for vertex in &face.vertices {
                for &next in sharing.get(vertex).into_iter().flatten() {
                    if !queued[next] {
                        queued[next] = true;
                        queue.push_back(next);
                    }
                }
            }
        }
    }
    seams
}

/// The seam points of a two-ring face, one on each ring circle.
///
/// A ring vertex that another edge also bounds keeps its stored position, and
/// the seam runs along the generator through it. Two such vertices off one
/// generator admit no seam. Without such a vertex, the seam lies opposite the
/// surface's reference direction.
fn ring_seam_points(
    circles: [(cadmpeg_ir::math::Point3, f64); 2],
    pinned: [Option<cadmpeg_ir::math::Point3>; 2],
    axis: cadmpeg_ir::math::Vector3,
    ref_direction: cadmpeg_ir::math::Vector3,
) -> Option<[cadmpeg_ir::math::Point3; 2]> {
    let on_circle = |(center, radius): (cadmpeg_ir::math::Point3, f64),
                     direction: cadmpeg_ir::math::Vector3| {
        cadmpeg_ir::math::Point3::new(
            center.x + direction.x * radius,
            center.y + direction.y * radius,
            center.z + direction.z * radius,
        )
    };
    let radial = |(center, _): (cadmpeg_ir::math::Point3, f64), point: cadmpeg_ir::math::Point3| {
        let offset = cadmpeg_ir::math::Vector3::new(
            point.x - center.x,
            point.y - center.y,
            point.z - center.z,
        );
        let along = offset.dot(axis);
        let radial = cadmpeg_ir::math::Vector3::new(
            offset.x - axis.x * along,
            offset.y - axis.y * along,
            offset.z - axis.z * along,
        );
        let norm = radial.norm();
        (norm > 0.0).then(|| {
            cadmpeg_ir::math::Vector3::new(radial.x / norm, radial.y / norm, radial.z / norm)
        })
    };
    let direction = match pinned {
        [Some(point), _] => radial(circles[0], point)?,
        [None, Some(point)] => radial(circles[1], point)?,
        [None, None] => {
            cadmpeg_ir::math::Vector3::new(-ref_direction.x, -ref_direction.y, -ref_direction.z)
        }
    };
    let mut seam = [
        on_circle(circles[0], direction),
        on_circle(circles[1], direction),
    ];
    for (slot, stored) in seam.iter_mut().zip(pinned) {
        if let Some(stored) = stored {
            if stored.distance(*slot) > PINNED_SEAM_ALIGNMENT_MM {
                return None;
            }
            *slot = stored;
        }
    }
    Some(seam)
}

/// Largest distance at which a stored ring vertex lies on the seam line
/// through the other ring's stored vertex.
const PINNED_SEAM_ALIGNMENT_MM: f64 = 1.0e-3;

/// Distance in millimetres within which a vertex lies at a sphere pole: the
/// modeller linear resolution, `1e-8` m.
const POLE_VERTEX_RESOLUTION_MM: f64 = 1.0e-5;

/// Angle between two meridians, in radians, up to which they are one meridian.
const POLE_ANGLE_RESOLUTION: f64 = 1.0e-9;

/// Distance in millimetres within which a vertex of an edge that is a point lies
/// at a sphere pole: the largest of the linear resolution and the tolerances
/// that the edge and the vertex state.
pub(crate) fn pole_allowance(stated: [Option<f64>; 2]) -> f64 {
    stated
        .into_iter()
        .flatten()
        .fold(POLE_VERTEX_RESOLUTION_MM, f64::max)
}

/// The poles of `sphere`: the one along its axis, then the one against it.
pub(crate) fn sphere_poles(
    sphere: &cadmpeg_ir::geometry::analytic::SphereSurface,
) -> [cadmpeg_ir::math::Point3; 2] {
    let center = sphere.center().get();
    let axis = sphere.frame().axis().as_raw();
    let radius = sphere.radius().get();
    [radius, -radius].map(|along| {
        cadmpeg_ir::math::Point3::new(
            center.x + along * axis.x,
            center.y + along * axis.y,
            center.z + along * axis.z,
        )
    })
}

/// The edge at a pole that closes the ring of one sphere face.
struct PoleSeam {
    face_index: usize,
    loop_id: LoopId,
    /// The coedges of the ring without the edge.
    ring: Vec<CoedgeId>,
    /// The place of the edge in the ring.
    after_pole: usize,
    point: cadmpeg_ir::math::Point3,
    vertex: VertexId,
    /// The parameter line at the pole, from the angle at which the ring
    /// arrives.
    line: cadmpeg_ir::geometry::pcurve::LinePcurve,
    /// The angle to the one at which the ring leaves.
    amount: f64,
}

/// The inputs of the sphere-seam synthesis.
#[derive(Clone, Copy)]
pub struct SphereSeamInputs<'a> {
    /// The host policy that names the scope and kind text.
    pub policy: &'a dyn EmittedProjectionHost,
    /// The scope role the host mints under.
    pub scope_role: XtScopeRole,
    /// The identity key prefix of a seam over one edge, as
    /// `<prefix><edge key>`.
    pub edge_key_prefix: &'static str,
    /// The identity key prefix of a seam over one face, as
    /// `<prefix><face ordinal>`.
    pub face_key_prefix: &'static str,
    /// The provenance label the seam records share.
    pub label: &'static str,
}

/// The sphere seam records one synthesis stages, in application order.
#[derive(Debug, Default)]
pub struct SphereSeams {
    /// The writes to apply.
    pub steps: Vec<SeamStep>,
}

/// Synthesize the degenerate seam curve and pole seam of sphere faces.
///
/// A four-coedge sphere face with three circle edges and one curve-less edge
/// whose vertices lie at one pole, within the tolerances of the edge and the
/// vertex, gets a degenerate curve at that pole for that edge. A three-circle
/// sphere face whose ring has a vertex at a pole gets a closed seam edge at
/// that vertex, one coedge, and one pcurve from the angle at which the ring
/// arrives at the pole to the one at which it leaves, with the face ring
/// extended; a ring with no vertex at a pole gets none.
///
/// # Errors
///
/// Returns [`CodecError::Malformed`] when a generated carrier, ring, or pcurve
/// range does not admit.
pub fn synthesize_sphere_seams(
    arenas: BrepArenas<'_>,
    inputs: SphereSeamInputs<'_>,
) -> Result<SphereSeams, CodecError> {
    let BrepArenas {
        faces,
        surfaces,
        loops,
        coedges,
        edges,
        curves,
        points,
        vertices,
    } = arenas;
    if !surfaces.iter().any(|surface| {
        matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_))
        )
    }) {
        return Ok(SphereSeams::default());
    }
    let surface_geometry = surfaces
        .iter()
        .map(|surface| (&surface.id, &surface.geometry))
        .collect::<HashMap<_, _>>();
    let loop_coedges = loops
        .iter()
        .map(|lp| (&lp.id, lp.coedges()))
        .collect::<HashMap<_, _>>();
    let coedge_edges = coedges
        .iter()
        .map(|coedge| (&coedge.id, &coedge.edge))
        .collect::<HashMap<_, _>>();
    let edge_indices = edges
        .iter()
        .enumerate()
        .map(|(index, edge)| (&edge.id, index))
        .collect::<HashMap<_, _>>();
    let curve_geometry = curves
        .iter()
        .map(|curve| (&curve.id, &curve.geometry))
        .collect::<HashMap<_, _>>();
    let mut seams = SphereSeams::default();
    // Phase one writes from a private copy so phase two sees its effect.
    let mut edges_local = edges.to_vec();
    let mut curves_local = curves.to_vec();
    let positions = points
        .iter()
        .map(|point| (&point.id, point.position().get()))
        .collect::<HashMap<_, _>>();
    let vertex_points = vertices
        .iter()
        .filter_map(|vertex| {
            let tolerance = vertex.tolerance.map(PositiveLength::get);
            Some((&vertex.id, (*positions.get(&vertex.point)?, tolerance)))
        })
        .collect::<HashMap<_, _>>();
    let mut existing = Vec::new();
    for face in faces {
        let Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface))) =
            surface_geometry.get(&face.surface).copied()
        else {
            continue;
        };
        let mut face_loops = face.loops.stated();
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
                if edges_local[*index].curve().is_none() {
                    seam_edges.push(*index);
                }
            }
        }
        let circle_count = coedge_ids
            .iter()
            .filter_map(|coedge| coedge_edges.get(coedge).copied())
            .filter_map(|edge| edge_indices.get(edge).copied())
            .filter(|index| {
                edges_local[*index]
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
            let edge = &edges_local[*edge_index];
            let edge_tolerance = edge.tolerance.map(PositiveLength::get);
            let pole = sphere_poles(sphere_surface).into_iter().find(|&pole| {
                edge.vertices().next().is_some()
                    && edge.vertices().all(|id| {
                        vertex_points.get(id).is_some_and(|(position, tolerance)| {
                            position.distance(pole) <= pole_allowance([edge_tolerance, *tolerance])
                        })
                    })
            });
            if let Some(pole) = pole {
                existing.push((*edge_index, pole));
            }
        }
    }
    for (edge_index, point) in existing {
        let Ok(degenerate) = cadmpeg_ir::geometry::analytic::DegenerateCurve::try_new(point) else {
            continue;
        };
        let key = format!(
            "{}{}",
            inputs.edge_key_prefix,
            edges_local[edge_index].id.key()
        );
        let curve_id: CurveId = mint(
            inputs.policy,
            inputs.scope_role,
            XtIdentityKind::Curve,
            XtProjectionSite::Curve,
            &IdentityCandidate {
                composite: Some(&key),
                ..IdentityCandidate::default()
            },
        )?;
        seams.steps.push(SeamStep::Note {
            id: (&curve_id).into(),
            tag: inputs.label,
        });
        seams.steps.push(SeamStep::Admit);
        let curve = Curve {
            parameter_range: None,
            id: curve_id.clone(),
            source_object: None,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(degenerate)),
        };
        seams.steps.push(SeamStep::Curve(curve.clone()));
        seams.steps.push(SeamStep::EdgeCurve {
            edge: edges_local[edge_index].id.clone(),
            curve: curve_id.clone(),
        });
        edges_local[edge_index]
            .set_curve(Some(curve_id))
            .map_err(CodecError::malformed)?;
        curves_local.push(curve);
    }

    let surfaces = surfaces
        .iter()
        .map(|surface| (&surface.id, surface))
        .collect::<HashMap<_, _>>();
    let loops = loops
        .iter()
        .map(|lp| (&lp.id, lp))
        .collect::<HashMap<_, _>>();
    let coedges = coedges
        .iter()
        .map(|coedge| (&coedge.id, coedge))
        .collect::<HashMap<_, _>>();
    let edges = edges_local
        .iter()
        .map(|edge| (&edge.id, edge))
        .collect::<HashMap<_, _>>();
    let curves = curves_local
        .iter()
        .map(|curve| (&curve.id, curve))
        .collect::<HashMap<_, _>>();
    let mut candidates = Vec::new();
    for (face_index, face) in faces.iter().enumerate() {
        let Some(surface) = surfaces.get(&face.surface) else {
            continue;
        };
        let Some(SolvedSurfaceGeometry::Sphere(sphere_surface)) = surface.geometry.solved() else {
            continue;
        };
        let radius = sphere_surface.radius().get();
        if face.loops.stated().count() != 1 {
            continue;
        }
        let Some(lp) = face.loops.stated().next().and_then(|id| loops.get(id)) else {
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
        if !all_circles {
            continue;
        }
        let axis = *sphere_surface.frame().axis().as_raw();
        // The seam lies at the pole that is a vertex of the ring; the north
        // pole takes precedence.
        let pole = [true, false]
            .into_iter()
            .zip(sphere_poles(sphere_surface))
            .find_map(|(upper, point)| {
                lp.coedges()
                    .iter()
                    .filter_map(|id| coedges.get(id))
                    .filter_map(|coedge| edges.get(&coedge.edge))
                    .flat_map(|edge| edge.vertices())
                    .filter(|vertex| {
                        vertex_points.get(vertex).is_some_and(|(position, _)| {
                            position.distance(point) <= POLE_VERTEX_RESOLUTION_MM
                        })
                    })
                    .min_by(|left, right| left.as_str().cmp(right.as_str()))
                    .map(|vertex| (point, upper, (*vertex).clone()))
            });
        let Some((seam_point, upper, pole_vertex)) = pole else {
            continue;
        };
        // The coedge at a position of the ring, as the vertex it starts from,
        // the vertex it ends at, and its direction of travel at the pole.
        let through = |position: usize| {
            let coedge = coedges.get(&lp.coedges()[position % lp.coedges().len()])?;
            let edge = edges.get(&coedge.edge)?;
            let Some(SolvedCurveGeometry::Circle(circle)) =
                curves.get(edge.curve()?)?.geometry.solved()
            else {
                return None;
            };
            let along = circle
                .frame()
                .axis()
                .as_raw()
                .cross(seam_point.vector_from(circle.center().get()));
            Some(match coedge.sense {
                Sense::Forward => (edge.start(), edge.end(), along),
                Sense::Reversed => (edge.end(), edge.start(), along.scale(-1.0)),
            })
        };
        // The seam follows the one coedge that arrives at the pole.
        let mut arrivals = (0..lp.coedges().len()).filter_map(|position| {
            let (_, end, along) = through(position)?;
            (end == Some(&pole_vertex)).then_some((position, along))
        });
        let (Some((arriving, inward)), None) = (arrivals.next(), arrivals.next()) else {
            continue;
        };
        let Some((_, _, outward)) =
            through(arriving + 1).filter(|(start, _, _)| *start == Some(&pole_vertex))
        else {
            continue;
        };
        let frame = sphere_surface.frame();
        let angle = |direction: cadmpeg_ir::math::Vector3| {
            let y = axis.cross(*frame.reference().as_raw());
            let side = radius.signum();
            (side * direction.dot(y))
                .portable_atan2(side * direction.dot(*frame.reference().as_raw()))
        };
        let arrival = angle(inward.scale(-1.0));
        let (direction, amount) = pole_travel(
            arrival,
            angle(outward),
            upper,
            face.sense == Sense::Reversed,
        );
        // Two meridians at one angle are the two sides of a cut from pole to
        // ring, so the face goes the whole way around the pole.
        let amount = if amount <= POLE_ANGLE_RESOLUTION
            || std::f64::consts::TAU - amount <= POLE_ANGLE_RESOLUTION
        {
            std::f64::consts::TAU
        } else {
            amount
        };
        let latitude = if upper {
            std::f64::consts::FRAC_PI_2
        } else {
            -std::f64::consts::FRAC_PI_2
        };
        let Ok(line) = cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            cadmpeg_ir::math::Point2::new(arrival, latitude),
            cadmpeg_ir::math::Point2::new(direction, 0.0),
        ) else {
            continue;
        };
        candidates.push(PoleSeam {
            face_index,
            loop_id: lp.id.clone(),
            ring: lp.coedges().to_vec(),
            after_pole: arriving + 1,
            point: seam_point,
            vertex: pole_vertex,
            line,
            amount,
        });
    }
    for PoleSeam {
        face_index,
        loop_id,
        mut ring,
        after_pole,
        point: seam_point,
        vertex: pole_vertex,
        line: pcurve,
        amount,
    } in candidates
    {
        let Ok(degenerate) = cadmpeg_ir::geometry::analytic::DegenerateCurve::try_new(seam_point)
        else {
            continue;
        };
        let key = format!("{}{face_index}", inputs.face_key_prefix);
        let curve_id: CurveId = mint(
            inputs.policy,
            inputs.scope_role,
            XtIdentityKind::Curve,
            XtProjectionSite::Curve,
            &IdentityCandidate {
                composite: Some(&key),
                ..IdentityCandidate::default()
            },
        )?;
        let edge_id: EdgeId = mint(
            inputs.policy,
            inputs.scope_role,
            XtIdentityKind::Edge,
            XtProjectionSite::Edge,
            &IdentityCandidate {
                composite: Some(&key),
                ..IdentityCandidate::default()
            },
        )?;
        let coedge_id: CoedgeId = mint(
            inputs.policy,
            inputs.scope_role,
            XtIdentityKind::Coedge,
            XtProjectionSite::Coedge,
            &IdentityCandidate {
                composite: Some(&key),
                ..IdentityCandidate::default()
            },
        )?;
        let pcurve_id: PcurveId = mint(
            inputs.policy,
            inputs.scope_role,
            XtIdentityKind::Pcurve,
            XtProjectionSite::Pcurve,
            &IdentityCandidate {
                composite: Some(&key),
                ..IdentityCandidate::default()
            },
        )?;
        for id in [
            cadmpeg_ir::annotations::AnnotationKey::from(&curve_id),
            cadmpeg_ir::annotations::AnnotationKey::from(&edge_id),
            cadmpeg_ir::annotations::AnnotationKey::from(&coedge_id),
            cadmpeg_ir::annotations::AnnotationKey::from(&pcurve_id),
        ] {
            seams.steps.push(SeamStep::Note {
                id,
                tag: inputs.label,
            });
        }
        seams.steps.push(SeamStep::Admit);
        seams.steps.push(SeamStep::Curve(Curve {
            parameter_range: None,
            id: curve_id.clone(),
            source_object: None,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(degenerate)),
        }));
        seams.steps.push(SeamStep::Admit);
        seams.steps.push(SeamStep::Edge(Edge {
            id: edge_id.clone(),
            carrier: cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(curve_id)),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                pole_vertex.clone(),
                pole_vertex,
            )),
            tolerance: None,
        }));
        let Some(travel) = cadmpeg_ir::units::FiniteVector::new([0.0, amount]) else {
            continue;
        };
        seams.steps.push(SeamStep::Admit);
        seams.steps.push(SeamStep::Pcurve(Pcurve {
            id: pcurve_id.clone(),
            geometry: PcurveGeometry::Line(pcurve),
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                None,
                Some(travel),
                None,
            ),
        }));
        ring.insert(after_pole, coedge_id.clone());
        let pcurve_uses = vec![cadmpeg_ir::topology::PcurveUse {
            pcurve: pcurve_id,
            isoparametric: None,
            parameter_range: Some(
                cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::new(travel.get())
                    .map_err(CodecError::malformed)?,
            ),
        }];
        seams.steps.push(SeamStep::Admit);
        seams.steps.push(SeamStep::Coedge(IrCoedge {
            id: coedge_id.clone(),
            owner_loop: loop_id.clone(),
            edge: edge_id,
            radial_next: coedge_id.clone(),
            sense: Sense::Forward,
            use_curve: None,
            pcurves: pcurve_uses,
        }));
        let ring = cadmpeg_ir::topology::LoopRing::new(ring, Vec::new()).map_err(|error| {
            CodecError::malformed(format_args!(
                "generated sphere seam ring is invalid: {error}"
            ))
        })?;
        seams.steps.push(SeamStep::LoopBoundary {
            loop_id,
            boundary: IrLoopBoundary::Ring(ring),
        });
    }
    Ok(seams)
}

#[cfg(test)]
mod tests;
