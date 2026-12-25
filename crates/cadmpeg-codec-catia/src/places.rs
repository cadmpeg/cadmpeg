// SPDX-License-Identifier: Apache-2.0
//! The places of the geometry entities of one document by their identities, and
//! the walks from a face to the points of its boundary.
//!
//! A pass that changes entities in place keeps one [`Places`] while no entity is
//! added or removed. A pass that only reads can use `ModelIndex` of the IR.

use std::collections::HashMap;

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, LoopId, PcurveId, PointId, SurfaceId, VertexId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{Coedge, Sense};

/// The steps along each edge of a sampled loop that is not a line.
const RING_STEPS: u32 = 16;

pub(crate) struct Places {
    pub(crate) loops: HashMap<LoopId, usize>,
    pub(crate) coedges: HashMap<CoedgeId, usize>,
    pub(crate) edges: HashMap<EdgeId, usize>,
    pub(crate) vertices: HashMap<VertexId, usize>,
    pub(crate) points: HashMap<PointId, usize>,
    pub(crate) curves: HashMap<CurveId, usize>,
    pub(crate) surfaces: HashMap<SurfaceId, usize>,
    pub(crate) pcurves: HashMap<PcurveId, usize>,
}

/// A loop as points: the start vertex of each use, then the steps along its
/// edge.
pub(crate) struct LoopRing {
    pub(crate) points: Vec<Point3>,
    /// An edge without an evaluated interval, which the ring crosses on the
    /// chord between its vertices.
    pub(crate) has_chord: bool,
}

impl Places {
    pub(crate) fn new(ir: &CadIr) -> Self {
        fn places<K: Eq + std::hash::Hash>(ids: impl Iterator<Item = K>) -> HashMap<K, usize> {
            ids.enumerate().map(|(place, id)| (id, place)).collect()
        }
        let geometry = &ir.geometry;
        Self {
            loops: places(geometry.loops.iter().map(|item| item.id.clone())),
            coedges: places(geometry.coedges.iter().map(|item| item.id.clone())),
            edges: places(geometry.edges.iter().map(|item| item.id.clone())),
            vertices: places(geometry.vertices.iter().map(|item| item.id.clone())),
            points: places(geometry.points.iter().map(|item| item.id.clone())),
            curves: places(geometry.curves.iter().map(|item| item.id.clone())),
            surfaces: places(geometry.surfaces.iter().map(|item| item.id.clone())),
            pcurves: places(geometry.pcurves.iter().map(|item| item.id.clone())),
        }
    }

    pub(crate) fn vertex_point(&self, ir: &CadIr, vertex: &VertexId) -> Option<Point3> {
        let vertex = ir.geometry.vertices.get(*self.vertices.get(vertex)?)?;
        let point = ir.geometry.points.get(*self.points.get(&vertex.point)?)?;
        Some(point.position().get())
    }

    /// The points of the start and the end vertex of the edge at `edge`.
    pub(crate) fn edge_ends(&self, ir: &CadIr, edge: usize) -> Option<[Point3; 2]> {
        let ends = ir.geometry.edges[edge].ends.as_ref()?;
        Some([
            self.vertex_point(ir, &ends.start)?,
            self.vertex_point(ir, &ends.end)?,
        ])
    }

    pub(crate) fn edge_curve<'ir>(
        &self,
        ir: &'ir CadIr,
        edge: usize,
    ) -> Option<&'ir CurveGeometry> {
        let curve = self.curves.get(ir.geometry.edges[edge].curve()?)?;
        Some(&ir.geometry.curves.get(*curve)?.geometry)
    }

    pub(crate) fn surface<'ir>(
        &self,
        ir: &'ir CadIr,
        surface: &SurfaceId,
    ) -> Option<&'ir SurfaceGeometry> {
        let surface = *self.surfaces.get(surface)?;
        Some(&ir.geometry.surfaces.get(surface)?.geometry)
    }

    /// The uses of a loop and the place of the edge of each. `None` where the
    /// loop, a use or an edge is not in the document.
    pub(crate) fn uses<'ir>(
        &self,
        ir: &'ir CadIr,
        boundary: &LoopId,
    ) -> Option<Vec<(&'ir Coedge, usize)>> {
        ir.geometry.loops[*self.loops.get(boundary)?]
            .coedges()
            .iter()
            .map(|id| {
                let coedge = &ir.geometry.coedges[*self.coedges.get(id)?];
                Some((coedge, *self.edges.get(&coedge.edge)?))
            })
            .collect()
    }

    /// The point at `fraction` of the stated interval of an edge. `None` where
    /// the edge has no evaluated curve or no interval.
    pub(crate) fn point_along(
        &self,
        admission: EvaluationAdmission<'_, '_>,
        ir: &CadIr,
        edge: usize,
        fraction: f64,
    ) -> Result<Option<Point3>, ResourceLimit> {
        let range = ir.geometry.edges[edge].param_range();
        let Some((curve, range)) = self.edge_curve(ir, edge).zip(range) else {
            return Ok(None);
        };
        let [start, end] = range.get();
        let parameter = start * (1.0 - fraction) + end * fraction;
        let point = cadmpeg_ir::eval::decode::curve_point(admission, curve, parameter);
        Ok(cadmpeg_ir::eval::finite_or_refusal(point)?.map(cadmpeg_ir::units::FinitePoint3::get))
    }

    /// The [`LoopRing`] of a loop. `None` where a part of the loop or the point
    /// of a vertex is not in the document.
    pub(crate) fn loop_ring(
        &self,
        admission: EvaluationAdmission<'_, '_>,
        ir: &CadIr,
        boundary: &LoopId,
    ) -> Result<Option<LoopRing>, ResourceLimit> {
        let Some(uses) = self.uses(ir, boundary) else {
            return Ok(None);
        };
        let mut ring = LoopRing {
            points: Vec::new(),
            has_chord: false,
        };
        for (coedge, edge) in uses {
            let Some([start, end]) = self.edge_ends(ir, edge) else {
                return Ok(None);
            };
            let reversed = coedge.sense == Sense::Reversed;
            ring.points.push(if reversed { end } else { start });
            let has_range = ir.geometry.edges[edge].param_range().is_some();
            let is_line = matches!(
                self.edge_curve(ir, edge),
                Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(_)))
            );
            if is_line && has_range {
                continue;
            }
            let joint = ring.points.len();
            for step in 1..RING_STEPS {
                let fraction = f64::from(step) / f64::from(RING_STEPS);
                let fraction = if reversed { 1.0 - fraction } else { fraction };
                let Some(point) = self.point_along(admission, ir, edge, fraction)? else {
                    ring.points.truncate(joint);
                    ring.has_chord = true;
                    break;
                };
                ring.points.push(point);
            }
        }
        Ok(Some(ring))
    }
}

/// The items by their identities. The first item with an identity stands.
pub(crate) fn first_by_id<'a, K, V>(items: impl Iterator<Item = (&'a K, V)>) -> HashMap<&'a K, V>
where
    K: Eq + std::hash::Hash,
{
    let mut index = HashMap::new();
    for (id, item) in items {
        index.entry(id).or_insert(item);
    }
    index
}

#[cfg(test)]
mod tests {
    use super::Places;
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::examples::unit_cube;
    use cadmpeg_ir::topology::{EdgeCarrier, Sense};

    #[test]
    fn a_ring_starts_each_use_at_its_vertex_and_crosses_an_open_edge_on_its_chord() {
        let mut ir = unit_cube().expect("cube");
        let boundary = ir.geometry.loops[0].id.clone();
        let places = Places::new(&ir);
        let ring = |ir: &_| {
            places
                .loop_ring(EvaluationAdmission::Standard, ir, &boundary)
                .expect("no limit")
                .expect("complete loop")
        };
        let lines = ring(&ir);
        assert!(!lines.has_chord);
        let uses = places.uses(&ir, &boundary).expect("complete loop");
        let starts: Vec<_> = uses
            .iter()
            .map(|(coedge, edge)| {
                let [start, end] = places.edge_ends(&ir, *edge).expect("edge ends");
                if coedge.sense == Sense::Forward {
                    start
                } else {
                    end
                }
            })
            .collect();
        assert_eq!(lines.points, starts);
        let open = uses[1].1;
        ir.geometry.edges[open].carrier = EdgeCarrier::new(None, None).expect("no carrier");
        let chord = ring(&ir);
        assert!(chord.has_chord);
        assert_eq!(chord.points, starts);
        ir.geometry.points.clear();
        assert!(places
            .loop_ring(EvaluationAdmission::Standard, &ir, &boundary)
            .expect("no limit")
            .is_none());
    }
}
