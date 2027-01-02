// SPDX-License-Identifier: Apache-2.0
//! Per-state shared recipe and selection indexes built over `StateRows`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::face_recipe::FaceRecipeIndex;
use super::pick_tags::PickTagIndex;
use super::recipe_index::RecipeTopologyIndex;
use super::selection::EdgeContextIndex;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::keyed_rows::LazyKeyedRows;
use cadmpeg_f3d_native::history_records::state_index::{StateRows, StateRowsStore};
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalTopology, AsmHistory, SharedVec,
};
use std::sync::{Arc, OnceLock, RwLock};

/// Mapping from surface carrier slot to sorted live face slots, preserving
/// multiplicity so duplicate `(face, carrier)` bindings disqualify a sole face.
pub(crate) struct SurfaceFacesIndex {
    by_carrier: FastMap<i64, Vec<i64>>,
}

impl SurfaceFacesIndex {
    fn build(
        faces: &LazyKeyedRows<i64>,
        bindings: &SharedVec<AsmHistoricalCarrierBinding>,
    ) -> Self {
        let mut by_carrier: FastMap<i64, Vec<i64>> = FastMap::default();
        for binding in bindings {
            if faces.rank(binding.entity).is_some() {
                by_carrier
                    .entry(binding.carrier)
                    .or_default()
                    .push(binding.entity);
            }
        }
        for slots in by_carrier.values_mut() {
            if slots.len() > 1 {
                slots.sort_unstable();
            }
        }
        Self { by_carrier }
    }

    #[inline]
    pub(crate) fn faces_on(&self, carrier: i64) -> &[i64] {
        self.by_carrier.get(&carrier).map_or(&[], Vec::as_slice)
    }

    #[inline]
    pub(crate) fn unique_faces_on(&self, carrier: i64) -> Vec<i64> {
        let mut slots = self.faces_on(carrier).to_vec();
        slots.dedup();
        slots
    }
}

/// Per-face carrier table built once from `face_surfaces` bindings.
pub(crate) struct FaceCarriersIndex {
    by_face: FastMap<i64, Option<i64>>,
}

impl FaceCarriersIndex {
    fn build(bindings: &SharedVec<AsmHistoricalCarrierBinding>) -> Self {
        let mut by_face = FastMap::with_capacity_and_hasher(
            bindings.len(),
            std::hash::BuildHasherDefault::default(),
        );
        cadmpeg_core::decode::extend_unique(
            &mut by_face,
            bindings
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

/// Shared lazy index set owned by one [`AsmHistoricalTopology`].
pub(crate) struct StateIndex {
    topology: Arc<AsmHistoricalTopology>,
    rows: OnceLock<Arc<StateRows>>,

    surface_faces: OnceLock<SurfaceFacesIndex>,
    face_carriers: OnceLock<FaceCarriersIndex>,

    face_recipes: OnceLock<FaceRecipeIndex>,
    recipe_topology: OnceLock<Arc<RecipeTopologyIndex>>,
    pick_tags: OnceLock<PickTagIndex>,
    edge_contexts: OnceLock<EdgeContextIndex>,
}

impl StateIndex {
    pub(crate) fn new(topology: Arc<AsmHistoricalTopology>) -> Self {
        let rows = Arc::new(StateRows::new(Arc::clone(&topology)));
        Self::with_rows(topology, rows)
    }

    fn with_rows(topology: Arc<AsmHistoricalTopology>, rows: Arc<StateRows>) -> Self {
        Self {
            topology,
            rows: OnceLock::from(rows),
            surface_faces: OnceLock::new(),
            face_carriers: OnceLock::new(),
            face_recipes: OnceLock::new(),
            recipe_topology: OnceLock::new(),
            pick_tags: OnceLock::new(),
            edge_contexts: OnceLock::new(),
        }
    }

    fn new_without_rows(topology: Arc<AsmHistoricalTopology>) -> Self {
        Self {
            topology,
            rows: OnceLock::new(),
            surface_faces: OnceLock::new(),
            face_carriers: OnceLock::new(),
            face_recipes: OnceLock::new(),
            recipe_topology: OnceLock::new(),
            pick_tags: OnceLock::new(),
            edge_contexts: OnceLock::new(),
        }
    }

    #[inline]
    pub(crate) const fn topology(&self) -> &Arc<AsmHistoricalTopology> {
        &self.topology
    }

    #[inline]
    pub(crate) fn rows(&self) -> Option<&Arc<StateRows>> {
        self.rows.get()
    }

    pub(crate) fn surface_faces(&self) -> &SurfaceFacesIndex {
        self.surface_faces.get_or_init(|| match self.rows.get() {
            Some(rows) => SurfaceFacesIndex::build(rows.faces(), &self.topology.face_surfaces),
            None => {
                let faces = LazyKeyedRows::new(&self.topology.faces);
                faces.ensure_dense();
                SurfaceFacesIndex::build(&faces, &self.topology.face_surfaces)
            }
        })
    }

    pub(crate) fn face_carriers(&self) -> &FaceCarriersIndex {
        self.face_carriers
            .get_or_init(|| FaceCarriersIndex::build(&self.topology.face_surfaces))
    }

    pub(super) fn face_recipes(&self) -> &FaceRecipeIndex {
        self.face_recipes.get_or_init(|| match self.rows.get() {
            Some(rows) => FaceRecipeIndex::from_rows(
                Arc::clone(rows.faces()),
                Arc::clone(rows.face_loops()),
                Arc::clone(rows.loop_coedges()),
                Arc::clone(rows.coedges()),
                Arc::clone(rows.edge_vertices()),
            ),
            None => FaceRecipeIndex::new(&self.topology),
        })
    }

    pub(super) fn recipe_topology(&self) -> &Arc<RecipeTopologyIndex> {
        self.recipe_topology
            .get_or_init(|| Arc::new(RecipeTopologyIndex::new(&self.topology)))
    }

    pub(super) fn pick_tags(&self) -> &PickTagIndex {
        self.pick_tags
            .get_or_init(|| PickTagIndex::new(&self.topology))
    }

    pub(super) fn edge_contexts(&self) -> &EdgeContextIndex {
        self.edge_contexts
            .get_or_init(|| EdgeContextIndex::new(&self.topology))
    }

    fn release_after_related(&mut self) {
        self.pick_tags.take();
        self.edge_contexts.take();
        self.surface_faces.take();
        self.face_carriers.take();
    }

    fn release_after_profiles(&mut self) {
        self.release_after_related();
        self.rows.take();
    }
}

/// Process-local store mapping each `(history, state)` pair to its shared lazy
/// [`StateIndex`] and underlying [`StateRowsStore`].
#[derive(Default)]
pub(crate) struct StateIndexStore {
    rows: StateRowsStore,
    entries: RwLock<FastMap<(usize, usize), Arc<StateIndex>>>,
    rows_released: bool,
}

impl StateIndexStore {
    #[inline]
    fn key(history: &AsmHistory, state: &AsmDeltaState) -> (usize, usize) {
        (
            std::ptr::from_ref(history).addr(),
            std::ptr::from_ref(state).addr(),
        )
    }

    pub(crate) const fn rows_store(&self) -> &StateRowsStore {
        &self.rows
    }

    pub(crate) fn get(
        &self,
        history: &AsmHistory,
        state: &AsmDeltaState,
    ) -> Option<Arc<StateIndex>> {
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
        let created = if self.rows_released {
            let topology = history.topology(state)?;
            StateIndex::new_without_rows(topology)
        } else {
            let rows = self.rows.get(history, state)?;
            let topology = Arc::clone(rows.topology());
            StateIndex::with_rows(topology, rows)
        };
        let mut map = self
            .entries
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Some(Arc::clone(
            map.entry(key).or_insert_with(|| Arc::new(created)),
        ))
    }

    pub(crate) fn get_by_index(
        &self,
        history: &AsmHistory,
        state_index: usize,
    ) -> Option<Arc<StateIndex>> {
        self.get(history, history.states().get(state_index)?)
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

    pub(crate) fn release_after_profiles(&mut self) {
        self.rows.clear();
        self.rows_released = true;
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
        self.rows_released = true;
        let map = self
            .entries
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        map.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::face_boundaries::preceding_support_face_slots;
    use crate::history::face_support::historical_face_support_contexts;
    use crate::history::topology_cache::TopologyQueryCache;
    use crate::test_support::history::{linked_state, tetrahedron_topology};
    use cadmpeg_f3d_native::history_records::fast_map::FastSet;
    use cadmpeg_f3d_native::history_records::AsmHistoricalCarrierBinding;
    use cadmpeg_ir::ids::FaceId;

    #[test]
    fn shared_state_index_builds_each_index_once_across_consumers_and_threads() {
        let mut s = linked_state(1, None);
        s.1 = Some(tetrahedron_topology());
        let history =
            crate::test_support::history::history("f3d:history".into(), 0, None, false, vec![s]);
        let state = &history.states()[0];
        let mut store = StateIndexStore::default();
        let barrier = std::sync::Barrier::new(4);

        let observed: Vec<[usize; 8]> = std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 0..4 {
                handles.push(scope.spawn(|| {
                    barrier.wait();
                    let shared = store.get(&history, state).expect("state index");
                    let rows = shared.rows().expect("rows before release");
                    let store_rows = store.rows_store().get(&history, state).expect("rows");
                    assert!(Arc::ptr_eq(rows, &store_rows));
                    [
                        Arc::as_ptr(&shared).addr(),
                        Arc::as_ptr(rows).addr(),
                        std::ptr::from_ref(shared.face_recipes()).addr(),
                        Arc::as_ptr(shared.recipe_topology()).addr(),
                        std::ptr::from_ref(shared.pick_tags()).addr(),
                        std::ptr::from_ref(shared.edge_contexts()).addr(),
                        std::ptr::from_ref(shared.surface_faces()).addr(),
                        std::ptr::from_ref(shared.face_carriers()).addr(),
                    ]
                }));
            }
            handles
                .into_iter()
                .map(|handle| handle.join().expect("thread"))
                .collect()
        });
        for row in &observed[1..] {
            assert_eq!(row, &observed[0]);
        }

        store.release_after_related();
        {
            let entry = store.get(&history, state).expect("state index");
            assert!(entry.pick_tags.get().is_none());
            assert!(entry.edge_contexts.get().is_none());
            assert!(entry.surface_faces.get().is_none());
            assert!(entry.face_carriers.get().is_none());
            assert!(entry.rows().is_some());
        }

        store.release_after_profiles();
        {
            let entry = store.get(&history, state).expect("state index");
            assert!(entry.rows().is_none());
            let first_recipe = std::ptr::from_ref(entry.face_recipes());
            assert!(entry.rows().is_none());
            let second_recipe = std::ptr::from_ref(entry.face_recipes());
            assert_eq!(first_recipe, second_recipe);
        }

        store.release_recipes();
        assert!(store
            .entries
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty());
    }

    #[test]
    fn surface_faces_keeps_duplicate_bindings_for_sole_face_and_dedups_for_support() {
        let mut topology = tetrahedron_topology();
        let face = topology.faces[0];
        let other_face = topology.faces[1];
        let carrier = 77;
        let mut result_topology = topology.clone();
        result_topology.face_surfaces = SharedVec::from(vec![AsmHistoricalCarrierBinding {
            entity: face,
            carrier,
        }]);
        topology.face_surfaces = SharedVec::from(vec![
            AsmHistoricalCarrierBinding {
                entity: face,
                carrier,
            },
            AsmHistoricalCarrierBinding {
                entity: face,
                carrier,
            },
        ]);
        let index = StateIndex::new(Arc::new(topology.clone()));

        assert_eq!(index.surface_faces().faces_on(carrier), &[face, face]);
        assert_eq!(index.surface_faces().unique_faces_on(carrier), &[face]);

        let face_id = FaceId::mint(format!("f3d:brep:entity#{face}")).expect("face id");
        assert!(preceding_support_face_slots(
            std::slice::from_ref(&face_id),
            &result_topology,
            &index,
        )
        .is_empty());

        let mut shared_topology = topology;
        shared_topology
            .face_surfaces
            .push(AsmHistoricalCarrierBinding {
                entity: other_face,
                carrier,
            });
        let shared_index = StateIndex::new(Arc::new(shared_topology));
        let history = crate::test_support::history::history(
            "f3d:history".into(),
            0,
            None,
            false,
            vec![linked_state(1, None)],
        );
        let other_face_id = FaceId::mint(format!("f3d:brep:entity#{other_face}")).expect("face id");
        let mut queries = TopologyQueryCache::default();
        let changed = FastSet::default();
        let contexts = historical_face_support_contexts(
            std::slice::from_ref(&other_face_id),
            &history,
            &shared_index,
            &changed,
            &mut queries,
        );
        assert_eq!(contexts.len(), 1);
        assert_eq!(contexts[0].preceding_face_slots, [face, other_face]);
    }
}
