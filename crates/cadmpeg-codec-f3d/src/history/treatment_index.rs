// SPDX-License-Identifier: Apache-2.0
//! Discover treatment supports lazily per immutable topology transition.
use super::blend_spine::{BlendSpine, EdgeRows};
use super::topology_cache::BoundaryEdges;
use super::treatment_candidates::treatment_face_supports;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::keyed_rows::KeyedRows;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use std::cell::OnceCell;
use std::sync::Arc;

type TransitionKey = (*const AsmHistoricalTopology, *const AsmHistoricalTopology);

pub(super) struct TreatmentIndex<'a> {
    pub(super) result_boundaries: Arc<BoundaryEdges>,
    pub(super) preceding_boundaries: Arc<BoundaryEdges>,
    preceding_edges: OnceCell<EdgeRows<'a>>,
    pub(super) supports: FastMap<i64, Option<(i64, Vec<i64>)>>,
    pub(super) radii: FastMap<i64, Option<f64>>,
    pub(super) spines: FastMap<i64, BlendSpine>,
}

impl<'a> TreatmentIndex<'a> {
    fn new(
        result_boundaries: Arc<BoundaryEdges>,
        preceding_boundaries: Arc<BoundaryEdges>,
    ) -> Self {
        Self {
            result_boundaries,
            preceding_boundaries,
            preceding_edges: OnceCell::new(),
            supports: FastMap::default(),
            radii: FastMap::default(),
            spines: FastMap::default(),
        }
    }

    pub(super) fn preceding_edges(&self, preceding: &'a AsmHistoricalTopology) -> &EdgeRows<'a> {
        self.preceding_edges
            .get_or_init(|| EdgeRows::new(preceding))
    }

    fn ensure_supports(
        &mut self,
        result: &'a AsmHistoricalTopology,
        preceding: &'a AsmHistoricalTopology,
        inserted_faces: &[i64],
    ) {
        let missing: Vec<i64> = inserted_faces
            .iter()
            .copied()
            .filter(|face| !self.supports.contains_key(face))
            .collect();
        if missing.is_empty() {
            return;
        }
        for &face in &missing {
            self.supports.insert(face, None);
        }
        let found = treatment_face_supports(&missing, result, preceding, &self.result_boundaries);
        if found.is_empty() {
            return;
        }
        let mut new_carriers = Vec::new();
        for (face, carrier, supports, _) in found {
            self.supports.insert(face, Some((carrier, supports)));
            if let std::collections::hash_map::Entry::Vacant(entry) = self.radii.entry(carrier) {
                entry.insert(None);
                new_carriers.push(carrier);
            }
        }
        if new_carriers.is_empty() {
            return;
        }
        new_carriers.sort_unstable();
        new_carriers.dedup();
        let radii_rows = KeyedRows::new(&result.surface_radii);
        let cylinder_rows = KeyedRows::new(&result.surface_cylinders);
        let axis_rows = KeyedRows::new(&result.surface_axes);
        let surfaces_sorted = result.surfaces.in_key_order();
        for carrier in new_carriers {
            let radius = radii_rows.sole(carrier).map(|row| row.radius);
            self.radii.insert(carrier, radius);
            let in_surfaces = if surfaces_sorted {
                result.surfaces.binary_search(&carrier).is_ok()
            } else {
                result.surfaces.contains(&carrier)
            };
            if !in_surfaces {
                continue;
            }
            let spine = match cylinder_rows.at_most_one(carrier) {
                Ok(Some(cyl)) => cyl
                    .axis
                    .unit()
                    .map(|direction| BlendSpine::Line { direction }),
                Ok(None) => axis_rows.sole(carrier).and_then(|axis| {
                    let finite = axis.origin.x.is_finite()
                        && axis.origin.y.is_finite()
                        && axis.origin.z.is_finite();
                    if radius.is_some() && finite {
                        axis.direction.unit().map(|direction| BlendSpine::Circle {
                            origin: axis.origin,
                            direction,
                        })
                    } else {
                        None
                    }
                }),
                Err(_) => None,
            };
            if let Some(spine) = spine {
                self.spines.insert(carrier, spine);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct TreatmentCache<'a> {
    entries: FastMap<TransitionKey, TreatmentIndex<'a>>,
    boundaries: FastMap<*const AsmHistoricalTopology, Arc<BoundaryEdges>>,
}

impl<'a> TreatmentCache<'a> {
    pub(super) fn get_for(
        &mut self,
        result: &'a AsmHistoricalTopology,
        preceding: &'a AsmHistoricalTopology,
        inserted_faces: &[i64],
    ) -> &TreatmentIndex<'a> {
        let key = (std::ptr::from_ref(result), std::ptr::from_ref(preceding));
        let index = self.entries.entry(key).or_insert_with(|| {
            let result_boundaries = self
                .boundaries
                .entry(std::ptr::from_ref(result))
                .or_insert_with(|| Arc::new(BoundaryEdges::new(result)))
                .clone();
            let preceding_boundaries = self
                .boundaries
                .entry(std::ptr::from_ref(preceding))
                .or_insert_with(|| Arc::new(BoundaryEdges::new(preceding)))
                .clone();
            TreatmentIndex::new(result_boundaries, preceding_boundaries)
        });
        index.ensure_supports(result, preceding, inserted_faces);
        index
    }
}
