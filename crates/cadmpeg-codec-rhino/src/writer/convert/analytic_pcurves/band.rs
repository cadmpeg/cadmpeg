// SPDX-License-Identifier: Apache-2.0
//! The seam edge that closes a band face, on a cylinder or a cone, in the
//! parameters of its surface.

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::surface_point;
use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, LoopId, VertexId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, LoopBoundary, LoopRing, Sense,
};

use super::{chained, coedge_trace, evaluated, joint_tolerance, Line, Revolved, Trace, SAMPLES};

/// A seam edge that the writer adds to a band face: the face, the edge, and
/// the two ring vertices that the edge joins.
pub(in crate::writer) struct Seam {
    pub(in crate::writer) face: String,
    pub(in crate::writer) edge: String,
    pub(in crate::writer) vertices: [String; 2],
}

/// The records that close a band face in the parameters of its surface: a
/// generator line between its two ring vertices, its edge, the two coedges
/// that use it, and the one loop that the face's two ring loops become.
pub(super) struct Band {
    face: String,
    kept: LoopId,
    merged: LoopId,
    moved: CoedgeId,
    ring: LoopRing,
    curve: Curve,
    edge: Edge,
    coedges: [Coedge; 2],
    vertices: [VertexId; 2],
}

impl Band {
    /// Adds the seam records to `ir` and joins the face's two loops into one.
    pub(super) fn add_to(self, ir: &mut CadIr) -> Seam {
        let geometry = &mut ir.geometry;
        let seam = Seam {
            face: self.face.clone(),
            edge: self.edge.id.as_str().to_owned(),
            vertices: self.vertices.map(|vertex| vertex.as_str().to_owned()),
        };
        geometry.curves.push(self.curve);
        geometry.edges.push(self.edge);
        geometry.coedges.extend(self.coedges);
        if let Some(coedge) = geometry
            .coedges
            .iter_mut()
            .find(|coedge| coedge.id == self.moved)
        {
            coedge.owner_loop = self.kept.clone();
        }
        if let Some(loop_) = geometry
            .loops
            .iter_mut()
            .find(|loop_| loop_.id == self.kept)
        {
            loop_.boundary = LoopBoundary::Ring(self.ring);
        }
        geometry.loops.retain(|loop_| loop_.id != self.merged);
        if let Some(face) = geometry
            .faces
            .iter_mut()
            .find(|face| face.id.as_str() == self.face)
        {
            face.loops = match face.loops {
                FaceLoops::Classified { .. } => FaceLoops::classified(self.kept, Vec::new()),
                _ => FaceLoops::unspecified(vec![self.kept]),
            };
        }
        seam
    }
}

/// The seam of a band face and the traces of its one joined loop. A band
/// face lies on a cylinder or a cone, states its two loops in full, and each
/// loop is one closed edge whose trace is a circle about the axis, with no
/// stated vertex use. The seam is the line between the two vertices: its
/// edge runs from the first loop's vertex to the second's. Its forward
/// coedge follows the first ring and its reversed coedge follows the second,
/// in the face's first loop. The face has no seam where the line misses the
/// surface at a sample beyond the joint tolerance, where an identity of a
/// seam record or of a pcurve of the joined loop is taken, or where the
/// joined loop does not close in the parameters. The loop closes only where
/// both vertices lie on one generator, within the joint tolerance, and the
/// two rings run opposite ways about the axis.
pub(super) fn seam(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    face: &Face,
    surface: &SurfaceGeometry,
    form: &Revolved,
    face_loops: &[Vec<&Coedge>],
) -> Result<Option<(Vec<Trace>, Band)>, ResourceLimit> {
    let [first, second] = face_loops else {
        return Ok(None);
    };
    let ([ring_a], [ring_b]) = (first.as_slice(), second.as_slice()) else {
        return Ok(None);
    };
    let stated = face.loops.stated().collect::<Vec<_>>();
    let [kept, merged] = stated.as_slice() else {
        return Ok(None);
    };
    let bare = |id: &LoopId| {
        ir.geometry.loops.iter().any(|loop_| {
            loop_.id == *id
                && matches!(&loop_.boundary, LoopBoundary::Ring(ring) if ring.vertex_uses().is_empty())
        })
    };
    if !bare(kept) || !bare(merged) {
        return Ok(None);
    }
    let vertex = |coedge: &Coedge| {
        let edge = ir
            .geometry
            .edges
            .iter()
            .find(|edge| edge.id == coedge.edge)?;
        let ends = edge.ends.as_ref()?;
        (ends.start == ends.end).then(|| ends.start.clone())
    };
    let position = |id: &VertexId| {
        let point = &ir
            .geometry
            .vertices
            .iter()
            .find(|vertex| vertex.id == *id)?
            .point;
        ir.geometry
            .points
            .iter()
            .find(|candidate| candidate.id == *point)
            .map(|point| point.position().get())
    };
    let (Some(vertex_a), Some(vertex_b)) = (vertex(ring_a), vertex(ring_b)) else {
        return Ok(None);
    };
    let (Some(from), Some(to)) = (position(&vertex_a), position(&vertex_b)) else {
        return Ok(None);
    };
    let Some(at_a) = form.parameters(from) else {
        return Ok(None);
    };
    let tolerance = joint_tolerance(ir);
    let chord = to.vector_from(from);
    let length = chord.norm();
    let direction = Vector3::new(chord.x / length, chord.y / length, chord.z / length);
    let ids = || -> Option<(CurveId, EdgeId, CoedgeId, CoedgeId)> {
        let face = face.id.as_str();
        let curve = CurveId::try_from(super::super::derived_id(face, "curve", "seam")?).ok()?;
        let edge = EdgeId::try_from(super::super::derived_id(face, "edge", "seam")?).ok()?;
        let forward =
            CoedgeId::try_from(super::super::derived_id(face, "coedge", "seam-forward")?).ok()?;
        let reversed =
            CoedgeId::try_from(super::super::derived_id(face, "coedge", "seam-reversed")?).ok()?;
        let pcurves = [&ring_a.id, &forward, &ring_b.id, &reversed]
            .map(|coedge| super::super::derived_id(coedge.as_str(), "pcurve", "analytic"));
        let geometry = &ir.geometry;
        let taken = geometry.curves.iter().any(|record| record.id == curve)
            || geometry.edges.iter().any(|record| record.id == edge)
            || geometry
                .coedges
                .iter()
                .any(|record| record.id == forward || record.id == reversed)
            || pcurves.iter().any(|pcurve| {
                pcurve.as_deref().is_none_or(|pcurve| {
                    geometry
                        .pcurves
                        .iter()
                        .any(|record| record.id.as_str() == pcurve)
                })
            });
        (!taken).then_some((curve, edge, forward, reversed))
    };
    let Some((curve_id, edge_id, forward, reversed)) = ids() else {
        return Ok(None);
    };
    let (Ok(line), Ok(carrier)) = (
        LineCurve::try_new(from, direction),
        EdgeCarrier::new(Some(curve_id.clone()), Some([0.0, length])),
    ) else {
        return Ok(None);
    };
    let seam_trace = |coedge: &CoedgeId, sense: Sense| Line {
        coedge: coedge.clone(),
        sense,
        from: 0.0,
        to: length,
        start: at_a,
        rate: Point2::new(0.0, direction.dot(form.z)),
    };
    let outward = seam_trace(&forward, Sense::Forward);
    for fraction in SAMPLES {
        let uv = outward.at(length * fraction);
        let on_line = Point3::new(
            from.x + chord.x * fraction,
            from.y + chord.y * fraction,
            from.z + chord.z * fraction,
        );
        let Some(on_surface) = evaluated(surface_point(
            EvaluationAdmission::Write(ctx),
            surface,
            uv.u,
            uv.v,
        ))?
        else {
            return Ok(None);
        };
        if on_line.distance(on_surface.get()) > tolerance {
            return Ok(None);
        }
    }
    let (Ok(trace_a @ Trace::Line(_)), Ok(trace_b @ Trace::Line(_))) = (
        coedge_trace(ctx, ir, surface, form, ring_a)?,
        coedge_trace(ctx, ir, surface, form, ring_b)?,
    ) else {
        return Ok(None);
    };
    let traced = vec![
        trace_a,
        Trace::Line(outward),
        trace_b,
        Trace::Line(seam_trace(&reversed, Sense::Reversed)),
    ];
    let Some(chain) = chained(ir, form, traced) else {
        return Ok(None);
    };
    let Ok(ring) = LoopRing::new(
        vec![
            ring_a.id.clone(),
            forward.clone(),
            ring_b.id.clone(),
            reversed.clone(),
        ],
        Vec::new(),
    ) else {
        return Ok(None);
    };
    let coedge = |id: &CoedgeId, partner: &CoedgeId, sense: Sense| Coedge {
        id: id.clone(),
        owner_loop: (*kept).clone(),
        edge: edge_id.clone(),
        radial_next: partner.clone(),
        sense,
        pcurves: Vec::new(),
        use_curve: None,
    };
    let coedges = [
        coedge(&forward, &reversed, Sense::Forward),
        coedge(&reversed, &forward, Sense::Reversed),
    ];
    Ok(Some((
        chain,
        Band {
            face: face.id.as_str().to_owned(),
            kept: (*kept).clone(),
            merged: (*merged).clone(),
            moved: ring_b.id.clone(),
            ring,
            curve: Curve {
                id: curve_id,
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
                parameter_range: None,
                source_object: None,
            },
            edge: Edge {
                id: edge_id,
                carrier,
                ends: Some(EdgeEnds::new(vertex_a.clone(), vertex_b.clone())),
                tolerance: None,
            },
            coedges,
            vertices: [vertex_a, vertex_b],
        },
    )))
}
