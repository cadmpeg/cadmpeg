// SPDX-License-Identifier: Apache-2.0
//! Per-state shared lazy row indexes for historical ASM topologies.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::fast_map::{FastMap, FastSet};
use super::keyed_rows::{LazyKeyedRows, Several};
use super::{
    AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalCurveAxis,
    AsmHistoricalCylinder, AsmHistoricalEdge, AsmHistoricalOptionalCarrierBinding,
    AsmHistoricalPlane, AsmHistoricalPoint, AsmHistoricalRelation, AsmHistoricalSurfaceAxis,
    AsmHistoricalSurfaceRadius, AsmHistoricalTopology, AsmHistory, SharedVec,
};
use cadmpeg_ir::math::Point3;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StateRowsCounts {
    pub states: usize,
    pub keyed_tables: usize,
}

#[derive(Default)]
struct StateRowsStats {
    states: AtomicUsize,
    keyed_tables: AtomicUsize,
}

impl StateRowsStats {
    fn snapshot(&self) -> StateRowsCounts {
        StateRowsCounts {
            states: self.states.load(Ordering::Relaxed),
            keyed_tables: self.keyed_tables.load(Ordering::Relaxed),
        }
    }
}

/// Live entity slot lookup that owns its backing `SharedVec<i64>` handle.
pub struct SlotSet {
    slots: SharedVec<i64>,
    sorted: bool,
    fallback: OnceLock<FastSet<i64>>,
}

impl SlotSet {
    fn new(slots: &SharedVec<i64>) -> Self {
        let sorted = slots.in_key_order();
        Self {
            slots: slots.clone(),
            sorted,
            fallback: OnceLock::new(),
        }
    }

    #[inline]
    pub fn contains(&self, slot: i64) -> bool {
        if self.sorted {
            let pos = self.slots.partition_point(|&value| value < slot);
            return self.slots.get(pos).copied() == Some(slot);
        }
        self.fallback
            .get_or_init(|| self.slots.iter().copied().collect())
            .contains(&slot)
    }

    pub const fn rows(&self) -> &SharedVec<i64> {
        &self.slots
    }
}

/// Shared lazy keyed tables for one `(history, state)` snapshot.
///
/// Each field clones only the `SharedVec` page handle it needs and avoids
/// retaining the parent `AsmHistoricalTopology` allocation.
pub struct StateRows {
    stats: Option<Arc<StateRowsStats>>,

    faces_raw: OnceLock<Arc<LazyKeyedRows<i64>>>,
    faces: OnceLock<SlotSet>,
    edges: OnceLock<SlotSet>,

    face_surfaces: OnceLock<LazyKeyedRows<AsmHistoricalCarrierBinding>>,
    surface_planes: OnceLock<LazyKeyedRows<AsmHistoricalPlane>>,
    surface_cylinders: OnceLock<LazyKeyedRows<AsmHistoricalCylinder>>,
    surface_axes: OnceLock<LazyKeyedRows<AsmHistoricalSurfaceAxis>>,
    surface_radii: OnceLock<LazyKeyedRows<AsmHistoricalSurfaceRadius>>,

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
    const fn new(stats: Option<Arc<StateRowsStats>>) -> Self {
        Self {
            stats,
            faces_raw: OnceLock::new(),
            faces: OnceLock::new(),
            edges: OnceLock::new(),
            face_surfaces: OnceLock::new(),
            surface_planes: OnceLock::new(),
            surface_cylinders: OnceLock::new(),
            surface_axes: OnceLock::new(),
            surface_radii: OnceLock::new(),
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

    pub const fn standalone() -> Self {
        Self::new(None)
    }

    #[inline]
    fn note_keyed(&self) {
        if let Some(stats) = &self.stats {
            stats.keyed_tables.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn faces_rows(&self, topology: &AsmHistoricalTopology) -> &Arc<LazyKeyedRows<i64>> {
        self.faces_raw.get_or_init(|| {
            self.note_keyed();
            let rows = LazyKeyedRows::new(&topology.faces);
            rows.ensure_dense();
            Arc::new(rows)
        })
    }

    pub fn faces(&self, topology: &AsmHistoricalTopology) -> &SlotSet {
        self.faces.get_or_init(|| SlotSet::new(&topology.faces))
    }

    pub fn edges(&self, topology: &AsmHistoricalTopology) -> &SlotSet {
        self.edges.get_or_init(|| SlotSet::new(&topology.edges))
    }

    pub fn face_surfaces(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> &LazyKeyedRows<AsmHistoricalCarrierBinding> {
        self.face_surfaces.get_or_init(|| {
            self.note_keyed();
            let rows = LazyKeyedRows::new(&topology.face_surfaces);
            rows.ensure_dense();
            rows
        })
    }

    pub fn surface_planes(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> &LazyKeyedRows<AsmHistoricalPlane> {
        self.surface_planes.get_or_init(|| {
            self.note_keyed();
            let rows = LazyKeyedRows::new(&topology.surface_planes);
            rows.ensure_dense();
            rows
        })
    }

    pub fn surface_cylinders(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> &LazyKeyedRows<AsmHistoricalCylinder> {
        self.surface_cylinders.get_or_init(|| {
            self.note_keyed();
            let rows = LazyKeyedRows::new(&topology.surface_cylinders);
            rows.ensure_dense();
            rows
        })
    }

    pub fn surface_axes(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> &LazyKeyedRows<AsmHistoricalSurfaceAxis> {
        self.surface_axes.get_or_init(|| {
            self.note_keyed();
            let rows = LazyKeyedRows::new(&topology.surface_axes);
            rows.ensure_dense();
            rows
        })
    }

    pub fn surface_radii(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> &LazyKeyedRows<AsmHistoricalSurfaceRadius> {
        self.surface_radii.get_or_init(|| {
            self.note_keyed();
            let rows = LazyKeyedRows::new(&topology.surface_radii);
            rows.ensure_dense();
            rows
        })
    }

    pub fn face_loops(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> &Arc<LazyKeyedRows<AsmHistoricalRelation>> {
        self.face_loops.get_or_init(|| {
            self.note_keyed();
            let rows = LazyKeyedRows::new(&topology.face_loops);
            rows.ensure_dense();
            Arc::new(rows)
        })
    }

    pub fn loop_coedges(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> &Arc<LazyKeyedRows<AsmHistoricalRelation>> {
        self.loop_coedges.get_or_init(|| {
            self.note_keyed();
            let rows = LazyKeyedRows::new(&topology.loop_coedges);
            rows.ensure_dense();
            Arc::new(rows)
        })
    }

    pub fn coedges(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> &Arc<LazyKeyedRows<AsmHistoricalCoedge>> {
        self.coedges.get_or_init(|| {
            self.note_keyed();
            let rows = LazyKeyedRows::new(&topology.coedge_topology);
            rows.ensure_dense();
            Arc::new(rows)
        })
    }

    pub fn edge_vertices(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> &Arc<LazyKeyedRows<AsmHistoricalEdge>> {
        self.edge_vertices.get_or_init(|| {
            self.note_keyed();
            let rows = LazyKeyedRows::new(&topology.edge_vertices);
            rows.ensure_dense();
            Arc::new(rows)
        })
    }

    pub fn vertex_points(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> &LazyKeyedRows<AsmHistoricalCarrierBinding> {
        self.vertex_points.get_or_init(|| {
            self.note_keyed();
            let rows = LazyKeyedRows::new(&topology.vertex_points);
            rows.ensure_dense();
            rows
        })
    }

    pub fn point_positions(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> &LazyKeyedRows<AsmHistoricalPoint> {
        self.point_positions.get_or_init(|| {
            self.note_keyed();
            let rows = LazyKeyedRows::new(&topology.point_positions);
            rows.ensure_dense();
            rows
        })
    }

    pub fn edge_curves(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> &LazyKeyedRows<AsmHistoricalOptionalCarrierBinding> {
        self.edge_curves.get_or_init(|| {
            self.note_keyed();
            let rows = LazyKeyedRows::new(&topology.edge_curves);
            rows.ensure_dense();
            rows
        })
    }

    pub fn curve_axes(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> &LazyKeyedRows<AsmHistoricalCurveAxis> {
        self.curve_axes.get_or_init(|| {
            self.note_keyed();
            let rows = LazyKeyedRows::new(&topology.curve_axes);
            rows.ensure_dense();
            rows
        })
    }

    pub fn sole_vertex_position(
        &self,
        topology: &AsmHistoricalTopology,
        vertex: i64,
    ) -> Option<Point3> {
        let point = self.vertex_points(topology).sole(vertex)?.carrier;
        Some(self.point_positions(topology).sole(point)?.position)
    }

    pub fn visit_edges(
        &self,
        topology: &AsmHistoricalTopology,
        face: i64,
        mut visit: impl FnMut(Option<i64>) -> Option<()>,
    ) -> Option<()> {
        let Some(loops) = self.face_loops(topology).sole(face) else {
            return visit(None);
        };
        let loop_coedges = self.loop_coedges(topology);
        let coedges = self.coedges(topology);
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
        topology: &AsmHistoricalTopology,
        face: i64,
        mut visit: impl FnMut(i64) -> Option<()>,
    ) -> Option<()> {
        let loops = self.face_loops(topology).sole(face)?;
        let loop_coedges = self.loop_coedges(topology);
        let coedges = self.coedges(topology);
        for &loop_ in &loops.member_refs {
            for &coedge in &loop_coedges.sole(loop_)?.member_refs {
                visit(coedges.sole(coedge)?.edge)?;
            }
        }
        Some(())
    }

    pub fn stated_face_points(&self, topology: &AsmHistoricalTopology, face: i64) -> Vec<Point3> {
        let mut points = Vec::new();
        let edge_vertices = self.edge_vertices(topology);
        self.visit_edges(topology, face, |edge| {
            let edge = edge.and_then(|edge| edge_vertices.sole(edge));
            for vertex in edge
                .into_iter()
                .flat_map(|row| [row.start_vertex, row.end_vertex])
            {
                if let Some(position) = self.sole_vertex_position(topology, vertex) {
                    if !points.contains(&position) {
                        points.push(position);
                    }
                }
            }
            Some(())
        });
        points
    }

    pub fn complete_face_points(
        &self,
        topology: &AsmHistoricalTopology,
        face: i64,
    ) -> Option<Vec<Point3>> {
        let mut points = Vec::new();
        let mut closed_edges_only = true;
        let edge_vertices = self.edge_vertices(topology);
        self.visit_complete_edges(topology, face, |edge| {
            let edge = edge_vertices.sole(edge)?;
            closed_edges_only &= edge.start_vertex == edge.end_vertex;
            for vertex in [edge.start_vertex, edge.end_vertex] {
                let position = self.sole_vertex_position(topology, vertex)?;
                if !points.contains(&position) {
                    points.push(position);
                }
            }
            Some(())
        })?;
        (points.len() >= 3 || (closed_edges_only && !points.is_empty())).then_some(points)
    }

    pub fn surface_of_face(
        &self,
        topology: &AsmHistoricalTopology,
        face: i64,
    ) -> Result<Option<i64>, Several> {
        Ok(self
            .face_surfaces(topology)
            .at_most_one(face)?
            .map(|binding| binding.carrier))
    }
}

/// Process-local store mapping each `(history, state)` pair to its shared lazy
/// [`StateRows`].
pub struct StateRowsStore {
    entries: RwLock<FastMap<(usize, usize), Arc<StateRows>>>,
    stats: Arc<StateRowsStats>,
}

impl Default for StateRowsStore {
    fn default() -> Self {
        Self {
            entries: RwLock::new(FastMap::default()),
            stats: Arc::new(StateRowsStats::default()),
        }
    }
}

impl StateRowsStore {
    #[inline]
    fn key(history: &AsmHistory, state: &AsmDeltaState) -> (usize, usize) {
        (
            std::ptr::from_ref(history).addr(),
            std::ptr::from_ref(state).addr(),
        )
    }

    pub fn get(&self, history: &AsmHistory, state: &AsmDeltaState) -> Arc<StateRows> {
        let key = Self::key(history, state);
        {
            let map = self
                .entries
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(entry) = map.get(&key) {
                return Arc::clone(entry);
            }
        }
        let mut map = self
            .entries
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(map.entry(key).or_insert_with(|| {
            self.stats.states.fetch_add(1, Ordering::Relaxed);
            Arc::new(StateRows::new(Some(Arc::clone(&self.stats))))
        }))
    }

    pub fn clear(&mut self) {
        let map = self
            .entries
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        map.clear();
    }

    pub fn stats(&self) -> StateRowsCounts {
        self.stats.snapshot()
    }
}
