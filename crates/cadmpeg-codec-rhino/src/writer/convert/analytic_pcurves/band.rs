// SPDX-License-Identifier: Apache-2.0
//! The seam edge that closes a band face, on a cylinder or a cone, in the
//! parameters of its surface.

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, LoopId, VertexId};
use cadmpeg_ir::index::StandardIndex;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::topology::band_seam::BandSeam;
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, LoopBoundary, Sense,
};

use cadmpeg_lower::parameter_line::ParameterLine;

use super::{is_bare_ring, position, stated_write_tolerance, FaceChart, Path, Trace};

pub(in crate::writer) struct Seam {
    pub(in crate::writer) face: String,
    pub(in crate::writer) edge: String,
    pub(in crate::writer) vertices: [String; 2],
}

pub(super) struct Band {
    face: String,
    kept: LoopId,
    merged: LoopId,
    moved: CoedgeId,
    curve: Curve,
    seam: BandSeam,
    vertices: [VertexId; 2],
}

impl Band {
    pub(super) fn add_to(self, ir: &mut CadIr) -> Seam {
        let geometry = &mut ir.geometry;
        let seam = Seam {
            face: self.face.clone(),
            edge: self.seam.edge.id.as_str().to_owned(),
            vertices: self.vertices.map(|vertex| vertex.as_str().to_owned()),
        };
        geometry.curves.push(self.curve);
        geometry.edges.push(self.seam.edge);
        geometry.coedges.extend(self.seam.coedges);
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
            loop_.boundary = LoopBoundary::Ring(self.seam.ring);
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

pub(super) fn seam(
    ctx: &DecodeContext<'_>,
    chart: &FaceChart<'_, '_>,
    face: &Face,
    face_loops: &[Vec<&Coedge>],
) -> Result<Option<(Vec<Trace>, Band)>, ResourceLimit> {
    let index = chart.index;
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
    if !is_bare_ring(index, kept) || !is_bare_ring(index, merged) {
        return Ok(None);
    }
    let vertex = |coedge: &Coedge| {
        let edge = index.edges(coedge.edge.as_str(), StandardIndex)?;
        let ends = edge.ends.as_ref()?;
        (ends.start == ends.end).then(|| ends.start.clone())
    };
    let (Some(vertex_a), Some(vertex_b)) = (vertex(ring_a), vertex(ring_b)) else {
        return Ok(None);
    };
    let (Some(from), Some(to)) = (position(index, &vertex_a), position(index, &vertex_b)) else {
        return Ok(None);
    };
    let edge_tol = |coedge: &Coedge| {
        stated_write_tolerance(
            index
                .edges(coedge.edge.as_str(), StandardIndex)
                .and_then(|edge| edge.tolerance),
            index.ir(),
        )
    };
    let tolerance = edge_tol(ring_a).max(edge_tol(ring_b));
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
        let taken = index.curves(curve.as_str(), StandardIndex).is_some()
            || index.edges(edge.as_str(), StandardIndex).is_some()
            || index.coedges(forward.as_str(), StandardIndex).is_some()
            || index.coedges(reversed.as_str(), StandardIndex).is_some()
            || pcurves.iter().any(|pcurve| {
                pcurve
                    .as_deref()
                    .is_none_or(|pcurve| index.pcurves(pcurve, StandardIndex).is_some())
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
    let carried = SolvedCurveGeometry::Line(line);
    let Some((outward, _)) = ParameterLine::on_revolved(&chart.form, &carried, [0.0, length], 0.0)
    else {
        return Ok(None);
    };
    let carried = CurveGeometry::Solved(carried);
    let admission = EvaluationAdmission::Write(ctx);
    if !outward.follows(admission, index, chart.surface, &carried, tolerance)? {
        return Ok(None);
    }
    let seam_trace = |coedge: &CoedgeId, sense: Sense| Trace {
        coedge: coedge.clone(),
        sense,
        tolerance,
        path: Path::Line(outward),
    };
    let (Ok(trace_a), Ok(trace_b)) = (chart.trace(ctx, ring_a)?, chart.trace(ctx, ring_b)?) else {
        return Ok(None);
    };
    if !trace_a.is_line() || !trace_b.is_line() {
        return Ok(None);
    }
    let traced = vec![
        trace_a,
        seam_trace(&forward, Sense::Forward),
        trace_b,
        seam_trace(&reversed, Sense::Reversed),
    ];
    let Ok(chain) = chart.chained(traced) else {
        return Ok(None);
    };
    let edge = Edge {
        ends: Some(EdgeEnds::new(vertex_a.clone(), vertex_b.clone())),
        ..Edge::new(edge_id, carrier)
    };
    let Ok(seam) = BandSeam::new(kept, [&ring_a.id, &ring_b.id], edge, [forward, reversed]) else {
        return Ok(None);
    };
    Ok(Some((
        chain,
        Band {
            face: face.id.as_str().to_owned(),
            kept: (*kept).clone(),
            merged: (*merged).clone(),
            moved: ring_b.id.clone(),
            curve: Curve::new(curve_id, carried),
            seam,
            vertices: [vertex_a, vertex_b],
        },
    )))
}
