// SPDX-License-Identifier: Apache-2.0
//! The singular trim that closes a cone face at its apex in the parameters
//! of its surface.

use std::f64::consts::TAU;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::codec::write::parameter_line::ParameterLine;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::revolved::{RevolvedForm, RevolvedProfile};
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::ids::{CoedgeId, EdgeId, LoopId, VertexId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, EdgeEnds, Face, LoopBoundary, LoopRing, Sense,
};

use super::{chained, coedge_trace, is_bare_ring, joint_tolerance, position, Line, Trace};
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
    index: &ModelIndex<'_>,
    face: &Face,
    surface: &SurfaceGeometry,
    form: &RevolvedForm,
    face_loops: &[Vec<&Coedge>],
) -> Result<Option<(Vec<Trace>, Apex)>, ResourceLimit> {
    let RevolvedProfile::Ruled { radius, slope, .. } = form.profile else {
        return Ok(None);
    };
    if slope == 0.0 {
        return Ok(None);
    }
    let stated = face.loops.stated().collect::<Vec<_>>();
    let ([coedges], [loop_id]) = (face_loops, stated.as_slice()) else {
        return Ok(None);
    };
    if !is_bare_ring(index, loop_id) {
        return Ok(None);
    }
    let mut traced = Vec::with_capacity(coedges.len() + 1);
    for coedge in coedges {
        let Ok(trace @ Trace::Line(_)) = coedge_trace(ctx, index, surface, form, coedge)? else {
            return Ok(None);
        };
        traced.push(trace);
    }
    let tolerance = joint_tolerance(index.ir());
    let height = -radius / slope;
    let apex = Point3::new(
        form.origin.x + form.z.x * height,
        form.origin.y + form.z.y * height,
        form.origin.z + form.z.z * height,
    );
    let end_vertex = |coedge: &Coedge| {
        let ends = index
            .edges(coedge.edge.as_str(), StandardIndex)?
            .ends
            .as_ref()?;
        Some(match coedge.sense {
            Sense::Forward => ends.end.clone(),
            Sense::Reversed => ends.start.clone(),
        })
    };
    let start_vertex = |coedge: &Coedge| {
        let ends = index
            .edges(coedge.edge.as_str(), StandardIndex)?
            .ends
            .as_ref()?;
        Some(match coedge.sense {
            Sense::Forward => ends.start.clone(),
            Sense::Reversed => ends.end.clone(),
        })
    };
    let at_apex = |id: &VertexId| {
        let distance = position(index, id)?.distance(apex);
        (distance <= tolerance).then_some(distance)
    };
    let count = coedges.len();
    let junctions = (0..count)
        .filter_map(|at| {
            let next = (at + 1) % count;
            let vertex = end_vertex(coedges[at])?;
            let distance = at_apex(&vertex)?;
            (start_vertex(coedges[next])? == vertex).then_some((at, vertex, distance))
        })
        .collect::<Vec<_>>();
    let [(junction, vertex, distance)] = junctions.as_slice() else {
        return Ok(None);
    };
    let travel = traced
        .iter()
        .map(|trace| {
            let [start, end] = trace.ends();
            end.u - start.u
        })
        .sum::<f64>();
    let scale = radius.max(1.0);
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
        let taken = index.edges(edge.as_str(), StandardIndex).is_some()
            || index.coedges(coedge.as_str(), StandardIndex).is_some()
            || coedges
                .iter()
                .map(|record| &record.id)
                .chain([&coedge])
                .any(|id| {
                    super::super::derived_id(id.as_str(), "pcurve", "analytic").is_none_or(
                        |pcurve| index.pcurves(pcurve.as_str(), StandardIndex).is_some(),
                    )
                });
        (!taken).then_some((edge, coedge))
    };
    let Some((edge_id, coedge_id)) = ids() else {
        return Ok(None);
    };
    let [_, arrival] = traced[*junction].ends();
    traced.insert(
        junction + 1,
        Trace::Line(Line {
            coedge: coedge_id.clone(),
            sense: Sense::Forward,
            image: ParameterLine::new(
                [0.0, travel.abs()],
                0.0,
                Point2::new(arrival.u, height),
                Point2::new(-travel.signum(), 0.0),
            ),
        }),
    );
    let Some(chain) = chained(index.ir(), form, traced) else {
        return Ok(None);
    };
    let mut ring = coedges
        .iter()
        .map(|coedge| coedge.id.clone())
        .collect::<Vec<_>>();
    ring.insert(junction + 1, coedge_id.clone());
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
