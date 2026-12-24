// SPDX-License-Identifier: Apache-2.0
//! Discover treatment supports once per immutable topology transition.
use super::blend_spine::{blend_spines, BlendSpine, EdgeRows};
use super::topology_cache::BoundaryEdges;
use super::topology_rows::unique_rows;
use super::treatment_candidates::treatment_face_supports;
use crate::history_records::AsmHistoricalTopology;
use std::collections::HashMap;
use std::sync::Arc;

type FastMap<K, V> = HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;

type TransitionKey = (*const AsmHistoricalTopology, *const AsmHistoricalTopology);
pub(super) struct TreatmentIndex<'a> {
    pub(super) result_boundaries: Arc<BoundaryEdges>,
    pub(super) preceding_boundaries: Arc<BoundaryEdges>,
    pub(super) preceding_edges: EdgeRows<'a>,
    pub(super) supports: FastMap<i64, (i64, Vec<i64>)>,
    pub(super) radii: FastMap<i64, Option<f64>>,
    pub(super) spines: FastMap<i64, BlendSpine>,
}
impl<'a> TreatmentIndex<'a> {
    fn new(
        result: &'a AsmHistoricalTopology,
        preceding: &'a AsmHistoricalTopology,
        result_boundaries: Arc<BoundaryEdges>,
        preceding_boundaries: Arc<BoundaryEdges>,
    ) -> Self {
        let result_faces = result.faces.to_vec();
        let supports =
            treatment_face_supports(&result_faces, result, preceding, &result_boundaries)
                .into_iter()
                .map(|(face, carrier, supports, _)| (face, (carrier, supports)))
                .collect::<FastMap<_, _>>();
        Self {
            result_boundaries,
            preceding_boundaries,
            preceding_edges: EdgeRows::new(preceding),
            supports,
            radii: unique_rows(
                result
                    .surface_radii
                    .iter()
                    .map(|row| (row.surface, row.radius)),
            ),
            spines: blend_spines(result),
        }
    }
}
#[derive(Default)]
pub(super) struct TreatmentCache<'a> {
    entries: FastMap<TransitionKey, TreatmentIndex<'a>>,
    boundaries: FastMap<*const AsmHistoricalTopology, Arc<BoundaryEdges>>,
}
impl<'a> TreatmentCache<'a> {
    fn boundary_for(&mut self, topology: &'a AsmHistoricalTopology) -> Arc<BoundaryEdges> {
        self.boundaries
            .entry(std::ptr::from_ref(topology))
            .or_insert_with(|| Arc::new(BoundaryEdges::new(topology)))
            .clone()
    }

    pub(super) fn get(
        &mut self,
        result: &'a AsmHistoricalTopology,
        preceding: &'a AsmHistoricalTopology,
    ) -> &TreatmentIndex<'a> {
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
