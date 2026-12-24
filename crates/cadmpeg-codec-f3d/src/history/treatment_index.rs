// SPDX-License-Identifier: Apache-2.0
//! Discover treatment supports once per immutable topology transition.
use super::treatment_candidates::FaceBoundaryIndex;
use crate::history_records::AsmHistoricalTopology;
use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::Arc;

type FastMap<K, V> = HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;

type TransitionKey = (*const AsmHistoricalTopology, *const AsmHistoricalTopology);
pub(super) struct TreatmentIndex {
    pub(super) result_boundaries: Arc<FaceBoundaryIndex>,
    pub(super) preceding_boundaries: Arc<FaceBoundaryIndex>,
    pub(super) supports: FastMap<i64, (i64, Vec<i64>)>,
    pub(super) radii: FastMap<i64, Option<f64>>,
    pub(super) spines: FastMap<i64, super::blend_spine::BlendSpine>,
}
impl TreatmentIndex {
    fn new(
        result: &AsmHistoricalTopology,
        preceding: &AsmHistoricalTopology,
        result_boundaries: Arc<FaceBoundaryIndex>,
        preceding_boundaries: Arc<FaceBoundaryIndex>,
    ) -> Self {
        let result_faces = result.faces.to_vec();
        let rows = super::treatment_candidates::treatment_face_supports_indexed(
            &result_faces,
            result,
            preceding,
            &result_boundaries,
        );
        let supports = rows
            .into_iter()
            .map(|(face, carrier, supports, _)| (face, (carrier, supports)))
            .collect::<FastMap<_, _>>();
        let mut radii = FastMap::with_capacity_and_hasher(
            result.surface_radii.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for radius in &result.surface_radii {
            radii
                .entry(radius.surface)
                .and_modify(|value| *value = None)
                .or_insert(Some(radius.radius));
        }
        Self {
            result_boundaries,
            preceding_boundaries,
            supports,
            radii,
            spines: super::blend_spine::blend_spines(result),
        }
    }
}
#[derive(Default)]
pub(super) struct TreatmentCache<'a> {
    entries: FastMap<TransitionKey, TreatmentIndex>,
    boundaries: FastMap<*const AsmHistoricalTopology, Arc<FaceBoundaryIndex>>,
    snapshots: PhantomData<&'a AsmHistoricalTopology>,
}
impl<'a> TreatmentCache<'a> {
    fn boundary_for(&mut self, topology: &'a AsmHistoricalTopology) -> Arc<FaceBoundaryIndex> {
        self.boundaries
            .entry(std::ptr::from_ref(topology))
            .or_insert_with(|| Arc::new(FaceBoundaryIndex::new(topology)))
            .clone()
    }

    pub(super) fn get(
        &mut self,
        result: &'a AsmHistoricalTopology,
        preceding: &'a AsmHistoricalTopology,
    ) -> &TreatmentIndex {
        let key = (std::ptr::from_ref(result), std::ptr::from_ref(preceding));
        if !self.entries.contains_key(&key) {
            let result_boundaries = self.boundary_for(result);
            let preceding_boundaries = self.boundary_for(preceding);
            let index =
                TreatmentIndex::new(result, preceding, result_boundaries, preceding_boundaries);
            self.entries.insert(key, index);
        }
        &self.entries[&key]
    }
}
