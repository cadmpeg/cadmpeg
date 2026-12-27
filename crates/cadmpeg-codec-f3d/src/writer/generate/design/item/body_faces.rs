// SPDX-License-Identifier: Apache-2.0
//! The faces of the design's bodies and the edges they share, indexed by
//! identity for the matching of result faces with profile curves.

use cadmpeg_ir::index::records::TopologyRecords;
use std::collections::HashMap;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::{BodyId, CoedgeId, EdgeId, FaceId};
use cadmpeg_ir::topology::Face;

use super::super::extrude::point;

pub(in super::super) struct BodyFaces<'a> {
    records: TopologyRecords<'a>,
    pub(in super::super) edges: HashMap<&'a EdgeId, Vec<(&'a CoedgeId, &'a FaceId)>>,
    face_edges: HashMap<&'a FaceId, Vec<&'a EdgeId>>,
    pub(in super::super) ends: HashMap<&'a EdgeId, [[f64; 3]; 2]>,
}

impl<'a> BodyFaces<'a> {
    pub(super) fn new(target: &'a CadIr) -> Self {
        let geometry = &target.geometry;
        let records = TopologyRecords::new(geometry);
        let mut edges = HashMap::<_, Vec<_>>::new();
        let mut face_edges = HashMap::<_, Vec<_>>::new();
        for coedge in &geometry.coedges {
            if let Some(face) = records
                .loops(coedge.owner_loop.as_str())
                .map(|face_loop| &face_loop.face)
            {
                edges
                    .entry(&coedge.edge)
                    .or_default()
                    .push((&coedge.id, face));
                face_edges.entry(face).or_default().push(&coedge.edge);
            }
        }
        let points = geometry
            .points
            .iter()
            .map(|at| (&at.id, point(at.position().get())))
            .collect::<HashMap<_, _>>();
        let vertices = geometry
            .vertices
            .iter()
            .filter_map(|vertex| Some((&vertex.id, *points.get(&vertex.point)?)))
            .collect::<HashMap<_, _>>();
        let ends = geometry
            .edges
            .iter()
            .filter_map(|edge| {
                let ends = edge.ends.as_ref()?;
                Some((
                    &edge.id,
                    [*vertices.get(&ends.start)?, *vertices.get(&ends.end)?],
                ))
            })
            .collect();
        Self {
            records,
            edges,
            face_edges,
            ends,
        }
    }

    pub(in super::super) fn of(
        &self,
        body: &BodyId,
    ) -> Vec<(&'a Face, Option<&'a SolvedSurfaceGeometry>)> {
        self.records
            .children()
            .stated_body_faces(body)
            .map(|face| {
                let surface = self.records.surfaces(face.surface.as_str());
                (face, surface.and_then(|surface| surface.geometry.solved()))
            })
            .collect()
    }

    pub(in super::super) fn edges_of(&self, face: &FaceId) -> &[&'a EdgeId] {
        self.face_edges.get(face).map_or(&[], Vec::as_slice)
    }

    /// Whether a circular edge's bounded interval covers `target` within `linear`.
    pub(in super::super) fn edge_covers_point(
        &self,
        edge_id: &EdgeId,
        target: [f64; 3],
        linear: f64,
    ) -> bool {
        let Some(edge) = self.records.edges(edge_id.as_str()) else {
            return false;
        };
        let Some(range) = edge.param_range() else {
            return true;
        };
        let [lo, hi] = range.get();
        let Some(curve) = edge
            .curve()
            .and_then(|id| self.records.curves(id.as_str()))
            .and_then(|curve| curve.geometry.solved())
        else {
            return true;
        };
        let cadmpeg_ir::geometry::SolvedCurveGeometry::Circle(circle) = curve else {
            return true;
        };
        let center = point(circle.center().get());
        let axis = circle.frame().axis().as_raw();
        let u = circle.frame().reference().as_raw();
        let v = [
            axis.y * u.z - axis.z * u.y,
            axis.z * u.x - axis.x * u.z,
            axis.x * u.y - axis.y * u.x,
        ];
        let offset = [
            target[0] - center[0],
            target[1] - center[1],
            target[2] - center[2],
        ];
        let along_axis = offset[0] * axis.x + offset[1] * axis.y + offset[2] * axis.z;
        if along_axis.abs() > linear {
            return false;
        }
        let x = offset[0] * u.x + offset[1] * u.y + offset[2] * u.z;
        let y = offset[0] * v[0] + offset[1] * v[1] + offset[2] * v[2];
        let radius = circle.radius().get();
        if (x.hypot(y) - radius).abs() > linear {
            return false;
        }
        let tau = std::f64::consts::TAU;
        const MIN_ARC_RADIUS: f64 = 1e-12;
        let tol = linear / radius.max(MIN_ARC_RADIUS);
        let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
        let mut theta = y.atan2(x);
        while theta < lo - tol {
            theta += tau;
        }
        while theta > hi + tol {
            theta -= tau;
        }
        theta >= lo - tol && theta <= hi + tol
    }
}
