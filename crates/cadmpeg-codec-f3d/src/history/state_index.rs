// SPDX-License-Identifier: Apache-2.0
//! Per-state shared recipe and selection indexes built over `StateRows`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::face_recipe::FaceRecipeIndex;
use super::pick_tags::PickTagIndex;
use super::recipe_index::RecipeTopologyIndex;
use super::selection::EdgeContextIndex;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::keyed_rows::LazyKeyedRows;
#[cfg(test)]
use cadmpeg_f3d_native::history_records::state_index::StateRowsCounts;
use cadmpeg_f3d_native::history_records::state_index::{SlotSet, StateRows, StateRowsStore};
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalCylinder, AsmHistoricalPlane,
    AsmHistoricalSurfaceAxis, AsmHistoricalSurfaceRadius, AsmHistoricalTopology, AsmHistory,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StateIndexCounts {
    pub(crate) states: usize,
    pub(crate) face_recipes: usize,
    pub(crate) recipe_topologies: usize,
    pub(crate) pick_tags: usize,
    pub(crate) edge_contexts: usize,
    pub(crate) surface_faces: usize,
    pub(crate) rows: StateRowsCounts,
}

#[derive(Default)]
struct StateIndexStats {
    states: AtomicUsize,
    face_recipes: AtomicUsize,
    recipe_topologies: AtomicUsize,
    pick_tags: AtomicUsize,
    edge_contexts: AtomicUsize,
    surface_faces: AtomicUsize,
}

impl StateIndexStats {
    #[cfg(test)]
    fn snapshot(&self, rows: StateRowsCounts) -> StateIndexCounts {
        StateIndexCounts {
            states: self.states.load(Ordering::Relaxed),
            face_recipes: self.face_recipes.load(Ordering::Relaxed),
            recipe_topologies: self.recipe_topologies.load(Ordering::Relaxed),
            pick_tags: self.pick_tags.load(Ordering::Relaxed),
            edge_contexts: self.edge_contexts.load(Ordering::Relaxed),
            surface_faces: self.surface_faces.load(Ordering::Relaxed),
            rows,
        }
    }
}

/// Mapping from surface carrier slot to sorted, deduplicated live face slots.
pub(crate) struct SurfaceFacesIndex {
    by_carrier: FastMap<i64, Vec<i64>>,
}

impl SurfaceFacesIndex {
    fn build(faces: &SlotSet, face_surfaces: &LazyKeyedRows<AsmHistoricalCarrierBinding>) -> Self {
        let mut by_carrier: FastMap<i64, Vec<i64>> = FastMap::default();
        for binding in face_surfaces.rows() {
            if faces.contains(binding.entity) {
                by_carrier
                    .entry(binding.carrier)
                    .or_default()
                    .push(binding.entity);
            }
        }
        for slots in by_carrier.values_mut() {
            if slots.len() > 1 {
                slots.sort_unstable();
                slots.dedup();
            }
        }
        Self { by_carrier }
    }

    #[inline]
    pub(crate) fn faces_on(&self, carrier: i64) -> &[i64] {
        self.by_carrier.get(&carrier).map_or(&[], Vec::as_slice)
    }
}

/// Per-face carrier table built once from `face_surfaces` bindings.
pub(crate) struct FaceCarriersIndex {
    by_face: FastMap<i64, Option<i64>>,
}

impl FaceCarriersIndex {
    fn build(face_surfaces: &LazyKeyedRows<AsmHistoricalCarrierBinding>) -> Self {
        let mut by_face = FastMap::with_capacity_and_hasher(
            face_surfaces.len(),
            std::hash::BuildHasherDefault::default(),
        );
        cadmpeg_core::decode::extend_unique(
            &mut by_face,
            face_surfaces
                .rows()
                .iter()
                .map(|binding| (binding.entity, binding.carrier)),
        );
        Self { by_face }
    }

    #[inline]
    pub(crate) fn carrier(&self, face: i64) -> Option<&Option<i64>> {
        self.by_face.get(&face)
    }
}

/// Shared lazy index set for one `(history, state)` snapshot.
pub(crate) struct StateIndex {
    stats: Option<Arc<StateIndexStats>>,
    rows: OnceLock<Arc<StateRows>>,

    surface_faces: OnceLock<SurfaceFacesIndex>,
    face_carriers: OnceLock<FaceCarriersIndex>,

    face_recipes: OnceLock<FaceRecipeIndex>,
    recipe_topology: OnceLock<Arc<RecipeTopologyIndex>>,
    pick_tags: OnceLock<PickTagIndex>,
    edge_contexts: OnceLock<EdgeContextIndex>,
}

impl StateIndex {
    fn new(rows: Arc<StateRows>, stats: Option<Arc<StateIndexStats>>) -> Self {
        Self {
            stats,
            rows: OnceLock::from(rows),
            surface_faces: OnceLock::new(),
            face_carriers: OnceLock::new(),
            face_recipes: OnceLock::new(),
            recipe_topology: OnceLock::new(),
            pick_tags: OnceLock::new(),
            edge_contexts: OnceLock::new(),
        }
    }

    pub(crate) fn standalone() -> Self {
        Self::new(Arc::new(StateRows::standalone()), None)
    }

    #[inline]
    fn rows(&self) -> &StateRows {
        self.rows
            .get_or_init(|| Arc::new(StateRows::standalone()))
            .as_ref()
    }

    pub(crate) fn faces(&self, topology: &AsmHistoricalTopology) -> &SlotSet {
        self.rows().faces(topology)
    }

    pub(crate) fn face_surfaces(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> &LazyKeyedRows<AsmHistoricalCarrierBinding> {
        self.rows().face_surfaces(topology)
    }

    pub(crate) fn surface_planes(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> &LazyKeyedRows<AsmHistoricalPlane> {
        self.rows().surface_planes(topology)
    }

    pub(crate) fn surface_cylinders(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> &LazyKeyedRows<AsmHistoricalCylinder> {
        self.rows().surface_cylinders(topology)
    }

    pub(crate) fn surface_axes(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> &LazyKeyedRows<AsmHistoricalSurfaceAxis> {
        self.rows().surface_axes(topology)
    }

    pub(crate) fn surface_radii(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> &LazyKeyedRows<AsmHistoricalSurfaceRadius> {
        self.rows().surface_radii(topology)
    }

    pub(crate) fn visit_complete_edges(
        &self,
        topology: &AsmHistoricalTopology,
        face: i64,
        visit: impl FnMut(i64) -> Option<()>,
    ) -> Option<()> {
        self.rows().visit_complete_edges(topology, face, visit)
    }

    pub(crate) fn surface_faces(&self, topology: &AsmHistoricalTopology) -> &SurfaceFacesIndex {
        self.surface_faces.get_or_init(|| {
            if let Some(stats) = &self.stats {
                stats.surface_faces.fetch_add(1, Ordering::Relaxed);
            }
            SurfaceFacesIndex::build(self.faces(topology), self.face_surfaces(topology))
        })
    }

    pub(crate) fn face_carriers(&self, topology: &AsmHistoricalTopology) -> &FaceCarriersIndex {
        self.face_carriers
            .get_or_init(|| FaceCarriersIndex::build(self.face_surfaces(topology)))
    }

    pub(super) fn face_recipes(&self, topology: &AsmHistoricalTopology) -> &FaceRecipeIndex {
        self.face_recipes.get_or_init(|| {
            if let Some(stats) = &self.stats {
                stats.face_recipes.fetch_add(1, Ordering::Relaxed);
            }
            let rows = self.rows();
            FaceRecipeIndex::from_rows(
                Arc::clone(rows.faces_rows(topology)),
                Arc::clone(rows.face_loops(topology)),
                Arc::clone(rows.loop_coedges(topology)),
                Arc::clone(rows.coedges(topology)),
                Arc::clone(rows.edge_vertices(topology)),
            )
        })
    }

    pub(super) fn recipe_topology(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> &Arc<RecipeTopologyIndex> {
        self.recipe_topology.get_or_init(|| {
            if let Some(stats) = &self.stats {
                stats.recipe_topologies.fetch_add(1, Ordering::Relaxed);
            }
            Arc::new(RecipeTopologyIndex::new(topology))
        })
    }

    pub(super) fn pick_tags(&self, topology: &AsmHistoricalTopology) -> &PickTagIndex {
        self.pick_tags.get_or_init(|| {
            if let Some(stats) = &self.stats {
                stats.pick_tags.fetch_add(1, Ordering::Relaxed);
            }
            PickTagIndex::new(topology)
        })
    }

    pub(super) fn edge_contexts(&self, topology: &AsmHistoricalTopology) -> &EdgeContextIndex {
        self.edge_contexts.get_or_init(|| {
            if let Some(stats) = &self.stats {
                stats.edge_contexts.fetch_add(1, Ordering::Relaxed);
            }
            EdgeContextIndex::new(topology)
        })
    }

    fn release_after_related(&mut self) {
        self.pick_tags.take();
        self.edge_contexts.take();
        self.surface_faces.take();
        self.face_carriers.take();
    }

    fn release_after_post_related(&mut self) {
        self.release_after_related();
    }

    fn release_after_profiles(&mut self) {
        self.release_after_post_related();
        self.rows.take();
    }

    fn release_recipes(&mut self) {
        self.face_recipes.take();
        self.recipe_topology.take();
    }
}

/// Process-local store mapping each `(history, state)` pair to its shared lazy
/// [`StateIndex`] and underlying [`StateRowsStore`].
pub(crate) struct StateIndexStore {
    rows: StateRowsStore,
    entries: RwLock<FastMap<(usize, usize), Arc<StateIndex>>>,
    stats: Arc<StateIndexStats>,
}

impl Default for StateIndexStore {
    fn default() -> Self {
        Self {
            rows: StateRowsStore::default(),
            entries: RwLock::new(FastMap::default()),
            stats: Arc::new(StateIndexStats::default()),
        }
    }
}

impl StateIndexStore {
    #[inline]
    fn key(history: &AsmHistory, state: &AsmDeltaState) -> (usize, usize) {
        (
            std::ptr::from_ref(history).addr(),
            std::ptr::from_ref(state).addr(),
        )
    }

    pub(crate) fn rows_store(&self) -> &StateRowsStore {
        &self.rows
    }

    pub(crate) fn get(&self, history: &AsmHistory, state: &AsmDeltaState) -> Arc<StateIndex> {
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
        let rows = self.rows.get(history, state);
        let mut map = self
            .entries
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(map.entry(key).or_insert_with(|| {
            self.stats.states.fetch_add(1, Ordering::Relaxed);
            Arc::new(StateIndex::new(rows, Some(Arc::clone(&self.stats))))
        }))
    }

    pub(crate) fn get_by_index(&self, history: &AsmHistory, state_index: usize) -> Arc<StateIndex> {
        match history.states().get(state_index) {
            Some(state) => self.get(history, state),
            None => Arc::new(StateIndex::standalone()),
        }
    }

    pub(crate) fn release_after_related(&mut self) {
        let map = self
            .entries
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for entry in map.values_mut() {
            if let Some(state) = Arc::get_mut(entry) {
                state.release_after_related();
            }
        }
    }

    pub(crate) fn release_after_post_related(&mut self) {
        let map = self
            .entries
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for entry in map.values_mut() {
            if let Some(state) = Arc::get_mut(entry) {
                state.release_after_post_related();
            }
        }
    }

    pub(crate) fn release_after_profiles(&mut self) {
        self.rows.clear();
        let map = self
            .entries
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for entry in map.values_mut() {
            if let Some(state) = Arc::get_mut(entry) {
                state.release_after_profiles();
            }
        }
    }

    pub(crate) fn release_recipes(&mut self) {
        self.rows.clear();
        let map = self
            .entries
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for entry in map.values_mut() {
            if let Some(state) = Arc::get_mut(entry) {
                state.release_recipes();
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn stats(&self) -> StateIndexCounts {
        self.stats.snapshot(self.rows.stats())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::history::{linked_state, tetrahedron_topology};

    #[test]
    fn shared_state_index_builds_each_index_once_across_consumers_and_threads() {
        let mut s = linked_state(1, None);
        s.1 = Some(tetrahedron_topology());
        let history =
            crate::test_support::history::history("f3d:history".into(), 0, None, false, vec![s]);
        let state = &history.states()[0];
        let topology = history.topology(state).expect("topology");
        let mut store = StateIndexStore::default();

        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 0..4 {
                handles.push(scope.spawn(|| {
                    let shared = store.get(&history, state);
                    let _ = shared.face_recipes(&topology);
                    let _ = shared.recipe_topology(&topology);
                    let _ = shared.pick_tags(&topology);
                    let _ = shared.edge_contexts(&topology);
                    let _ = shared.surface_faces(&topology);
                    let _ = shared.face_surfaces(&topology);
                    let _ = shared.surface_planes(&topology);
                    let _ = shared.surface_cylinders(&topology);
                    let _ = store
                        .rows_store()
                        .get(&history, state)
                        .face_surfaces(&topology);
                }));
            }
            for handle in handles {
                handle.join().expect("thread");
            }
        });

        let counts = store.stats();
        assert_eq!(counts.states, 1);
        assert_eq!(counts.rows.states, 1);
        assert_eq!(counts.face_recipes, 1);
        assert_eq!(counts.recipe_topologies, 1);
        assert_eq!(counts.pick_tags, 1);
        assert_eq!(counts.edge_contexts, 1);
        assert_eq!(counts.surface_faces, 1);
        let entry = store.get(&history, state);
        let rows = store.rows_store().get(&history, state);
        assert!(Arc::ptr_eq(entry.rows.get().expect("rows"), &rows));
        drop(entry);
        drop(rows);

        store.release_after_related();
        store.release_after_post_related();
        store.release_after_profiles();
        store.release_recipes();
        let entry = store.get(&history, state);
        assert!(entry.pick_tags.get().is_none());
        assert!(entry.edge_contexts.get().is_none());
        assert!(entry.surface_faces.get().is_none());
        assert!(entry.face_carriers.get().is_none());
        assert!(entry.face_recipes.get().is_none());
        assert!(entry.recipe_topology.get().is_none());
    }
}
