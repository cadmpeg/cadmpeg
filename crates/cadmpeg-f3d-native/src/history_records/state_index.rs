// SPDX-License-Identifier: Apache-2.0
//! Per-state shared lazy row indexes for historical ASM topologies.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::fast_map::FastMap;
use super::keyed_rows::LazyKeyedRows;
use super::{
    AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalCurveAxis,
    AsmHistoricalCylinder, AsmHistoricalEdge, AsmHistoricalOptionalCarrierBinding,
    AsmHistoricalPlane, AsmHistoricalPoint, AsmHistoricalRelation, AsmHistoricalTopology,
    AsmHistory,
};
use cadmpeg_ir::math::Point3;
use std::sync::{Arc, OnceLock, RwLock};

/// Shared lazy keyed tables bound to one [`AsmHistoricalTopology`].
pub struct StateRows {
    topology: Arc<AsmHistoricalTopology>,

    faces: OnceLock<Arc<LazyKeyedRows<i64>>>,
    face_surfaces: OnceLock<LazyKeyedRows<AsmHistoricalCarrierBinding>>,
    surface_planes: OnceLock<LazyKeyedRows<AsmHistoricalPlane>>,
    surface_cylinders: OnceLock<LazyKeyedRows<AsmHistoricalCylinder>>,

    face_loops: OnceLock<Arc<LazyKeyedRows<AsmHistoricalRelation>>>,
    loop_coedges: OnceLock<Arc<LazyKeyedRows<AsmHistoricalRelation>>>,
    coedges: OnceLock<Arc<LazyKeyedRows<AsmHistoricalCoedge>>>,
    edge_vertices: OnceLock<Arc<LazyKeyedRows<AsmHistoricalEdge>>>,
    vertex_points: OnceLock<LazyKeyedRows<AsmHistoricalCarrierBinding>>,
    point_positions: OnceLock<LazyKeyedRows<AsmHistoricalPoint>>,

    edge_curves: OnceLock<LazyKeyedRows<AsmHistoricalOptionalCarrierBinding>>,
    curve_axes: OnceLock<LazyKeyedRows<AsmHistoricalCurveAxis>>,
}

impl StateRows {
    pub fn new(topology: Arc<AsmHistoricalTopology>) -> Self {
        Self {
            topology,
            faces: OnceLock::new(),
            face_surfaces: OnceLock::new(),
            surface_planes: OnceLock::new(),
            surface_cylinders: OnceLock::new(),
            face_loops: OnceLock::new(),
            loop_coedges: OnceLock::new(),
            coedges: OnceLock::new(),
            edge_vertices: OnceLock::new(),
            vertex_points: OnceLock::new(),
            point_positions: OnceLock::new(),
            edge_curves: OnceLock::new(),
            curve_axes: OnceLock::new(),
        }
    }

    pub const fn topology(&self) -> &Arc<AsmHistoricalTopology> {
        &self.topology
    }

    pub fn faces(&self) -> &Arc<LazyKeyedRows<i64>> {
        self.faces.get_or_init(|| {
            let rows = LazyKeyedRows::new(&self.topology.faces);
            rows.ensure_dense();
            Arc::new(rows)
        })
    }

    pub fn face_surfaces(&self) -> &LazyKeyedRows<AsmHistoricalCarrierBinding> {
        self.face_surfaces.get_or_init(|| {
            let rows = LazyKeyedRows::new(&self.topology.face_surfaces);
            rows.ensure_dense();
            rows
        })
    }

    pub fn surface_planes(&self) -> &LazyKeyedRows<AsmHistoricalPlane> {
        self.surface_planes.get_or_init(|| {
            let rows = LazyKeyedRows::new(&self.topology.surface_planes);
            rows.ensure_dense();
            rows
        })
    }

    pub fn surface_cylinders(&self) -> &LazyKeyedRows<AsmHistoricalCylinder> {
        self.surface_cylinders.get_or_init(|| {
            let rows = LazyKeyedRows::new(&self.topology.surface_cylinders);
            rows.ensure_dense();
            rows
        })
    }

    pub fn face_loops(&self) -> &Arc<LazyKeyedRows<AsmHistoricalRelation>> {
        self.face_loops.get_or_init(|| {
            let rows = LazyKeyedRows::new(&self.topology.face_loops);
            rows.ensure_dense();
            Arc::new(rows)
        })
    }

    pub fn loop_coedges(&self) -> &Arc<LazyKeyedRows<AsmHistoricalRelation>> {
        self.loop_coedges.get_or_init(|| {
            let rows = LazyKeyedRows::new(&self.topology.loop_coedges);
            rows.ensure_dense();
            Arc::new(rows)
        })
    }

    pub fn coedges(&self) -> &Arc<LazyKeyedRows<AsmHistoricalCoedge>> {
        self.coedges.get_or_init(|| {
            let rows = LazyKeyedRows::new(&self.topology.coedge_topology);
            rows.ensure_dense();
            Arc::new(rows)
        })
    }

    pub fn edge_vertices(&self) -> &Arc<LazyKeyedRows<AsmHistoricalEdge>> {
        self.edge_vertices.get_or_init(|| {
            let rows = LazyKeyedRows::new(&self.topology.edge_vertices);
            rows.ensure_dense();
            Arc::new(rows)
        })
    }

    pub fn vertex_points(&self) -> &LazyKeyedRows<AsmHistoricalCarrierBinding> {
        self.vertex_points.get_or_init(|| {
            let rows = LazyKeyedRows::new(&self.topology.vertex_points);
            rows.ensure_dense();
            rows
        })
    }

    pub fn point_positions(&self) -> &LazyKeyedRows<AsmHistoricalPoint> {
        self.point_positions.get_or_init(|| {
            let rows = LazyKeyedRows::new(&self.topology.point_positions);
            rows.ensure_dense();
            rows
        })
    }

    pub fn edge_curves(&self) -> &LazyKeyedRows<AsmHistoricalOptionalCarrierBinding> {
        self.edge_curves.get_or_init(|| {
            let rows = LazyKeyedRows::new(&self.topology.edge_curves);
            rows.ensure_dense();
            rows
        })
    }

    pub fn curve_axes(&self) -> &LazyKeyedRows<AsmHistoricalCurveAxis> {
        self.curve_axes.get_or_init(|| {
            let rows = LazyKeyedRows::new(&self.topology.curve_axes);
            rows.ensure_dense();
            rows
        })
    }

    pub fn sole_vertex_position(&self, vertex: i64) -> Option<Point3> {
        let point = self.vertex_points().sole(vertex)?.carrier;
        Some(self.point_positions().sole(point)?.position)
    }

    pub fn visit_edges(
        &self,
        face: i64,
        mut visit: impl FnMut(Option<i64>) -> Option<()>,
    ) -> Option<()> {
        let Some(loops) = self.face_loops().sole(face) else {
            return visit(None);
        };
        let loop_coedges = self.loop_coedges();
        let coedges = self.coedges();
        for &loop_ in &loops.member_refs {
            let Some(rows) = loop_coedges.sole(loop_) else {
                visit(None)?;
                continue;
            };
            for &coedge in &rows.member_refs {
                let row = coedges.sole(coedge);
                visit(row.map(|row| row.edge))?;
            }
        }
        Some(())
    }

    pub fn visit_complete_edges(
        &self,
        face: i64,
        mut visit: impl FnMut(i64) -> Option<()>,
    ) -> Option<()> {
        let loops = self.face_loops().sole(face)?;
        let loop_coedges = self.loop_coedges();
        let coedges = self.coedges();
        for &loop_ in &loops.member_refs {
            for &coedge in &loop_coedges.sole(loop_)?.member_refs {
                visit(coedges.sole(coedge)?.edge)?;
            }
        }
        Some(())
    }

    pub fn stated_face_points(&self, face: i64) -> Vec<Point3> {
        let mut points = Vec::new();
        let edge_vertices = self.edge_vertices();
        self.visit_edges(face, |edge| {
            let edge = edge.and_then(|edge| edge_vertices.sole(edge));
            for vertex in edge
                .into_iter()
                .flat_map(|row| [row.start_vertex, row.end_vertex])
            {
                if let Some(position) = self.sole_vertex_position(vertex) {
                    if !points.contains(&position) {
                        points.push(position);
                    }
                }
            }
            Some(())
        });
        points
    }

    pub fn complete_face_points(&self, face: i64) -> Option<Vec<Point3>> {
        let mut points = Vec::new();
        let mut closed_edges_only = true;
        let edge_vertices = self.edge_vertices();
        self.visit_complete_edges(face, |edge| {
            let edge = edge_vertices.sole(edge)?;
            closed_edges_only &= edge.start_vertex == edge.end_vertex;
            for vertex in [edge.start_vertex, edge.end_vertex] {
                let position = self.sole_vertex_position(vertex)?;
                if !points.contains(&position) {
                    points.push(position);
                }
            }
            Some(())
        })?;
        (points.len() >= 3 || (closed_edges_only && !points.is_empty())).then_some(points)
    }
}

/// Process-local store mapping each `(history, state)` pair to its shared lazy
/// [`StateRows`].
#[derive(Default)]
pub struct StateRowsStore {
    entries: RwLock<FastMap<(usize, usize), Arc<StateRows>>>,
}

impl StateRowsStore {
    #[inline]
    fn key(history: &AsmHistory, state: &AsmDeltaState) -> (usize, usize) {
        (
            std::ptr::from_ref(history).addr(),
            std::ptr::from_ref(state).addr(),
        )
    }

    pub fn get(&self, history: &AsmHistory, state: &AsmDeltaState) -> Option<Arc<StateRows>> {
        let key = Self::key(history, state);
        {
            let map = self
                .entries
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(entry) = map.get(&key) {
                return Some(Arc::clone(entry));
            }
        }
        let topology = history.topology(state)?;
        let mut map = self
            .entries
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Some(Arc::clone(
            map.entry(key)
                .or_insert_with(|| Arc::new(StateRows::new(topology))),
        ))
    }

    pub fn clear(&mut self) {
        let map = self
            .entries
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        map.clear();
    }
}
