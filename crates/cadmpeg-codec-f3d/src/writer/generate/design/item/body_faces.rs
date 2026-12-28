// SPDX-License-Identifier: Apache-2.0
//! The faces of the design's bodies and the edges they share, indexed by
//! identity for the matching of result faces with profile curves.

use cadmpeg_ir::index::records::TopologyRecords;
use std::collections::HashMap;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::edge_range::conic_angle_within;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, CoedgeId, EdgeId, FaceId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::numeric::planar::segment::angle_in_sweep;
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
        let SolvedCurveGeometry::Circle(circle) = curve else {
            return true;
        };
        let [x, y, z] = target;
        conic_angle_within(curve, Point3::new(x, y, z), linear)
            .is_some_and(|angle| angle_in_sweep(angle, lo, hi, linear / circle.radius().get()))
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::math::portable::Portable;
    use cadmpeg_ir::scalar::ParameterInterval;
    use cadmpeg_test_support::solids::{solid_cylinder, CYLINDER_RADIUS};

    use super::BodyFaces;

    #[test]
    fn a_half_circle_covers_its_middle_wherever_its_range_starts() {
        for start in [0.0, -1.0e6, 1.0e12] {
            let mut ir = solid_cylinder();
            let edge = &mut ir.geometry.edges[0];
            edge.set_param_range(Some(
                ParameterInterval::new([start, start + 3.0]).expect("ordered range"),
            ));
            let edge = edge.id.clone();
            let bodies = BodyFaces::new(&ir);
            let at = |angle: f64| {
                [
                    CYLINDER_RADIUS * angle.portable_cos(),
                    CYLINDER_RADIUS * angle.portable_sin(),
                    0.0,
                ]
            };
            assert!(bodies.edge_covers_point(&edge, at(start + 1.5), 1e-6));
            assert!(!bodies.edge_covers_point(&edge, at(start - 1.5), 1e-6));
        }
    }
}
