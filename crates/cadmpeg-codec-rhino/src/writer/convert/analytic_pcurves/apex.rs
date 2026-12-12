// SPDX-License-Identifier: Apache-2.0
//! The singular trim that closes a cone face at its apex in the parameters
//! of its surface.

use std::f64::consts::TAU;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::ids::{CoedgeId, EdgeId, LoopId, VertexId};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, EdgeEnds, Face, LoopBoundary, LoopRing, Sense,
};

use super::{chained, coedge_trace, joint_tolerance, Line, Revolved, Trace};
use crate::writer::EPS_WRITE_DEGENERATE;

/// A singular trim that the writer adds to a cone face at its apex: the
/// face, the singular edge, and the apex vertex.
pub(in crate::writer) struct ApexTrim {
    pub(in crate::writer) face: String,
    pub(in crate::writer) edge: String,
    pub(in crate::writer) vertex: String,
}

/// The records that close a cone face at its apex: a singular edge at the
/// apex vertex, its one coedge, and the face's loop with that coedge between
/// the two generator lines that meet at the apex.
pub(super) struct Apex {
    face: String,
    loop_: LoopId,
    ring: LoopRing,
    edge: Edge,
    coedge: Coedge,
    vertex: VertexId,
}

impl Apex {
    /// Adds the singular edge and its coedge to `ir`, and puts the coedge in
    /// the face's loop.
    pub(super) fn add_to(self, ir: &mut CadIr) -> ApexTrim {
        let geometry = &mut ir.geometry;
        let trim = ApexTrim {
            face: self.face,
            edge: self.edge.id.as_str().to_owned(),
            vertex: self.vertex.as_str().to_owned(),
        };
        geometry.edges.push(self.edge);
        geometry.coedges.push(self.coedge);
        if let Some(loop_) = geometry
            .loops
            .iter_mut()
            .find(|loop_| loop_.id == self.loop_)
        {
            loop_.boundary = LoopBoundary::Ring(self.ring);
        }
        trim
    }
}

/// The apex trim of a cone face and the traces of its loop. The face lies
/// on a cone, states one loop with no stated vertex use, and every
/// coedge's trace is the parameter line of a line along a generator or a
/// circle about the axis. One coedge ends and the next starts at a vertex
/// within the joint tolerance of the cone's apex, which only lines along
/// generators reach, at exactly one place in the loop. The singular edge
/// takes the vertex's distance from the apex as its tolerance. The traces
/// of the loop run a net angle of more than zero and less than one turn,
/// so that the two lines lie on two generators, and no trace passes the
/// apex height in `v`, so that the apex trim lies on a side of the written
/// patch. The apex coedge follows the line that ends at the apex and runs
/// at the apex height through the opposite of that net angle, so that the
/// loop closes. The face has no apex trim where an identity of the apex
/// edge, of its coedge or of a pcurve of the loop is taken, or where the
/// loop with the apex coedge does not close in the parameters.
pub(super) fn trim(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    face: &Face,
    surface: &SurfaceGeometry,
    form: &Revolved,
    face_loops: &[Vec<&Coedge>],
) -> Result<Option<(Vec<Trace>, Apex)>, ResourceLimit> {
    if form.slope == 0.0 {
        return Ok(None);
    }
    let stated = face.loops.stated().collect::<Vec<_>>();
    let ([coedges], [loop_id]) = (face_loops, stated.as_slice()) else {
        return Ok(None);
    };
    if !ir.geometry.loops.iter().any(|loop_| {
        loop_.id == **loop_id
            && matches!(&loop_.boundary, LoopBoundary::Ring(ring) if ring.vertex_uses().is_empty())
    }) {
        return Ok(None);
    }
    let mut traced = Vec::with_capacity(coedges.len() + 1);
    for coedge in coedges {
        let Ok(trace @ Trace::Line(_)) = coedge_trace(ctx, ir, surface, form, coedge)? else {
            return Ok(None);
        };
        traced.push(trace);
    }
    let tolerance = joint_tolerance(ir);
    let height = -form.radius / form.slope;
    let apex = Point3::new(
        form.origin.x + form.z.x * height,
        form.origin.y + form.z.y * height,
        form.origin.z + form.z.z * height,
    );
    let end_vertex = |coedge: &Coedge| {
        let ends = ir
            .geometry
            .edges
            .iter()
            .find(|edge| edge.id == coedge.edge)?
            .ends
            .as_ref()?;
        Some(match coedge.sense {
            Sense::Forward => ends.end.clone(),
            Sense::Reversed => ends.start.clone(),
        })
    };
    let start_vertex = |coedge: &Coedge| {
        let ends = ir
            .geometry
            .edges
            .iter()
            .find(|edge| edge.id == coedge.edge)?
            .ends
            .as_ref()?;
        Some(match coedge.sense {
            Sense::Forward => ends.start.clone(),
            Sense::Reversed => ends.end.clone(),
        })
    };
    let at_apex = |id: &VertexId| {
        let point = &ir
            .geometry
            .vertices
            .iter()
            .find(|vertex| vertex.id == *id)?
            .point;
        let position = ir
            .geometry
            .points
            .iter()
            .find(|candidate| candidate.id == *point)?
            .position()
            .get();
        let distance = position.distance(apex);
        (distance <= tolerance).then_some(distance)
    };
    let count = coedges.len();
    let junctions = (0..count)
        .filter_map(|index| {
            let next = (index + 1) % count;
            let vertex = end_vertex(coedges[index])?;
            let distance = at_apex(&vertex)?;
            (start_vertex(coedges[next])? == vertex).then_some((index, vertex, distance))
        })
        .collect::<Vec<_>>();
    let [(index, vertex, distance)] = junctions.as_slice() else {
        return Ok(None);
    };
    let travel = traced
        .iter()
        .map(|trace| {
            let [start, end] = trace.ends();
            end.u - start.u
        })
        .sum::<f64>();
    let scale = form.radius.max(1.0);
    if travel.abs() * scale <= tolerance || (TAU - travel.abs()) * scale <= tolerance {
        return Ok(None);
    }
    let offsets = traced
        .iter()
        .flat_map(Trace::ends)
        .map(|point| point.v - height)
        .collect::<Vec<_>>();
    let side = offsets
        .iter()
        .copied()
        .fold(0.0_f64, |far, offset| {
            if offset.abs() > far.abs() {
                offset
            } else {
                far
            }
        })
        .signum();
    if offsets
        .iter()
        .any(|offset| offset * side < -EPS_WRITE_DEGENERATE)
    {
        return Ok(None);
    }
    let ids = || -> Option<(EdgeId, CoedgeId)> {
        let face = face.id.as_str();
        let edge = EdgeId::try_from(super::super::derived_id(face, "edge", "apex")?).ok()?;
        let coedge = CoedgeId::try_from(super::super::derived_id(face, "coedge", "apex")?).ok()?;
        let geometry = &ir.geometry;
        let taken = geometry.edges.iter().any(|record| record.id == edge)
            || geometry.coedges.iter().any(|record| record.id == coedge)
            || coedges
                .iter()
                .map(|record| &record.id)
                .chain([&coedge])
                .any(|id| {
                    super::super::derived_id(id.as_str(), "pcurve", "analytic").is_none_or(
                        |pcurve| {
                            geometry
                                .pcurves
                                .iter()
                                .any(|record| record.id.as_str() == pcurve)
                        },
                    )
                });
        (!taken).then_some((edge, coedge))
    };
    let Some((edge_id, coedge_id)) = ids() else {
        return Ok(None);
    };
    let [_, arrival] = traced[*index].ends();
    traced.insert(
        index + 1,
        Trace::Line(Line {
            coedge: coedge_id.clone(),
            sense: Sense::Forward,
            from: 0.0,
            to: travel.abs(),
            start: Point2::new(arrival.u, height),
            rate: Point2::new(-travel.signum(), 0.0),
        }),
    );
    let Some(chain) = chained(ir, form, traced) else {
        return Ok(None);
    };
    let mut ring = coedges
        .iter()
        .map(|coedge| coedge.id.clone())
        .collect::<Vec<_>>();
    ring.insert(index + 1, coedge_id.clone());
    let Ok(ring) = LoopRing::new(ring, Vec::new()) else {
        return Ok(None);
    };
    Ok(Some((
        chain,
        Apex {
            face: face.id.as_str().to_owned(),
            loop_: (*loop_id).clone(),
            ring,
            edge: Edge {
                id: edge_id.clone(),
                carrier: EdgeCarrier::unbounded(None),
                ends: Some(EdgeEnds::new(vertex.clone(), vertex.clone())),
                tolerance: PositiveLength::new(*distance),
            },
            coedge: Coedge {
                id: coedge_id.clone(),
                owner_loop: (*loop_id).clone(),
                edge: edge_id,
                radial_next: coedge_id,
                sense: Sense::Forward,
                pcurves: Vec::new(),
                use_curve: None,
            },
            vertex: vertex.clone(),
        },
    )))
}
