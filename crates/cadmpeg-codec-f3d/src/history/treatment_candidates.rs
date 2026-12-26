// SPDX-License-Identifier: Apache-2.0
//! Edge treatment radius, edge, and face support candidates.

use super::body_closures::stable_ref;
use super::topology_cache::BoundaryEdges;
use super::treatment_index::TreatmentCache;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::keyed_rows::{unique_rows, KeyedRows};
use cadmpeg_f3d_native::history_records::surface_rows::StateRows;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalRelation, AsmHistoricalTopology, PagedSlots, SharedVec,
};

pub(super) fn terminal_edge_recipe_faces(
    primary: &[cadmpeg_ir::ids::FaceId],
    reference_faces: &[Vec<cadmpeg_ir::ids::FaceId>],
) -> Vec<cadmpeg_ir::ids::FaceId> {
    let mut faces = (primary.iter().chain(reference_faces.iter().flatten()))
        .cloned()
        .collect::<Vec<_>>();
    faces.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    faces.dedup();
    faces
}

pub(super) fn terminal_edge_recipe_reference_faces(
    references: &[cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
    local_topology_references: Option<&[std::num::NonZeroU32]>,
) -> Result<Vec<Vec<cadmpeg_ir::ids::FaceId>>, cadmpeg_core::CodecError> {
    let mut selected = Vec::new();
    let mut append =
        |reference: &cadmpeg_f3d_native::records::dimensions::DesignRecipeReference| {
            let faces = if reference.candidate_faces.is_empty() {
                &reference.alternate_selector_faces
            } else {
                &reference.candidate_faces
            };
            let faces = faces.clone();

            selected.push(faces);
            Ok::<(), cadmpeg_core::CodecError>(())
        };
    if let Some(ordinals) = local_topology_references {
        for ordinal in ordinals {
            if let Some(reference) = usize::try_from(ordinal.get())
                .ok()
                .and_then(|ordinal| ordinal.checked_sub(1))
                .and_then(|ordinal| references.get(ordinal))
            {
                append(reference)?;
            }
        }
    } else {
        for reference in references {
            append(reference)?;
        }
    }
    Ok(selected)
}

pub(super) fn treatment_radius_candidates<'a>(
    result_candidate_faces: Option<&[cadmpeg_ir::ids::FaceId]>,
    inserted_faces: &[i64],
    result: &'a AsmHistoricalTopology,
    preceding: &'a AsmHistoricalTopology,
    deleted_edges: &[i64],
    treatment_cache: &mut TreatmentCache<'a>,
) -> Vec<cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeTreatmentRadiusCandidate> {
    treatment_edge_candidates(
        result_candidate_faces,
        inserted_faces,
        result,
        preceding,
        deleted_edges,
        treatment_cache,
    )
    .0
}

pub(super) fn treatment_edge_candidates<'a>(
    result_candidate_faces: Option<&[cadmpeg_ir::ids::FaceId]>,
    inserted_faces: &[i64],
    result: &'a AsmHistoricalTopology,
    preceding: &'a AsmHistoricalTopology,
    deleted_edges: &[i64],
    treatment_cache: &mut TreatmentCache<'a>,
) -> (
    Vec<cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeTreatmentRadiusCandidate>,
    Vec<i64>,
) {
    if inserted_faces.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let index = treatment_cache.get_for(result, preceding, inserted_faces);
    let result_boundaries = &index.result_boundaries;
    let preceding_boundaries = &index.preceding_boundaries;
    let deleted_edge_set = deleted_edges.iter().copied().collect::<FastSet<_>>();
    let mut candidate_edges = FastSet::default();
    for edge in result_candidate_faces
        .into_iter()
        .flatten()
        .filter_map(|face| stable_ref(face.as_str()))
        .filter_map(|face| result_boundaries.get(face))
        .flatten()
        .copied()
    {
        candidate_edges.insert(edge);
    }
    let mut radii_out = Vec::new();
    let mut transitions_out = Vec::new();
    for inserted in inserted_faces {
        let Some((carrier, supports)) = index.supports.get(inserted).and_then(Option::as_ref)
        else {
            continue;
        };
        let Some(inserted_boundary) = result_boundaries.get(*inserted) else {
            continue;
        };

        let radius = index
            .radii
            .get(carrier)
            .copied()
            .flatten()
            .and_then(cadmpeg_ir::scalar::PositiveReal::new)
            .filter(|_| {
                candidate_edges.is_empty()
                    || inserted_boundary
                        .iter()
                        .any(|edge| candidate_edges.contains(edge))
            });
        for (_, edge) in shared_support_edges(supports, preceding_boundaries) {
            let admitted = deleted_edge_set.contains(&edge)
                && index.spines.get(carrier).is_none_or(|spine| {
                    spine.admits(index.preceding_edges(preceding).geometry(edge))
                });
            if !admitted {
                continue;
            }
            transitions_out.push(edge);
            if let Some(radius) = radius {
                radii_out.push(
                    cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeTreatmentRadiusCandidate {
                        edge_slot: edge,
                        radius,
                    },
                );
            }
        }
    }
    radii_out.sort_by(|left, right| {
        left.radius
            .get()
            .total_cmp(&right.radius.get())
            .then(left.edge_slot.cmp(&right.edge_slot))
    });
    radii_out
        .dedup_by(|left, right| left.radius == right.radius && left.edge_slot == right.edge_slot);
    transitions_out.sort_unstable_by(Ord::cmp);
    transitions_out.dedup();
    (radii_out, transitions_out)
}

pub(super) fn shared_support_edges<'a>(
    supports: &'a [i64],
    boundaries: &'a BoundaryEdges,
) -> impl Iterator<Item = ([i64; 2], i64)> + 'a {
    supports
        .iter()
        .enumerate()
        .flat_map(move |(ordinal, &left)| {
            supports[ordinal + 1..].iter().flat_map(move |&right| {
                boundaries
                    .shared(left, right)
                    .map(move |edge| ([left, right], edge))
            })
        })
}

struct SlotLookup<'a> {
    slots: &'a PagedSlots,
    sorted: bool,
    fallback: std::cell::OnceCell<FastSet<i64>>,
}

impl<'a> SlotLookup<'a> {
    fn new(slots: &'a PagedSlots) -> Self {
        Self {
            slots,
            sorted: slots.in_key_order(),
            fallback: std::cell::OnceCell::new(),
        }
    }

    fn contains(&self, slot: i64) -> bool {
        if self.sorted {
            self.slots.binary_search(&slot).is_ok()
        } else {
            self.fallback
                .get_or_init(|| self.slots.iter().copied().collect())
                .contains(&slot)
        }
    }
}

fn scoped_owners(
    relations: &SharedVec<AsmHistoricalRelation>,
    needed: &FastSet<i64>,
) -> FastMap<i64, Vec<i64>> {
    let mut owners: FastMap<i64, Vec<i64>> =
        FastMap::with_capacity_and_hasher(needed.len(), std::hash::BuildHasherDefault::default());
    if needed.is_empty() {
        return owners;
    }
    for relation in relations {
        for &member in &relation.member_refs {
            if needed.contains(&member) {
                owners.entry(member).or_default().push(relation.owner_ref);
            }
        }
    }
    owners
}

pub(super) fn treatment_face_supports(
    inserted_faces: &[i64],
    result: &AsmHistoricalTopology,
    preceding: &AsmHistoricalTopology,
    result_boundaries: &BoundaryEdges,
) -> Vec<(i64, i64, Vec<i64>, bool)> {
    if inserted_faces.is_empty() {
        return Vec::new();
    }
    let preceding_surfaces = SlotLookup::new(&preceding.surfaces);
    let result_carriers = KeyedRows::new(&result.face_surfaces);
    let mut candidates = Vec::new();
    let mut candidate_edges = FastSet::<i64>::default();
    for &inserted in inserted_faces {
        let Some(carrier) = result_carriers.sole(inserted).map(|row| row.carrier) else {
            continue;
        };
        if preceding_surfaces.contains(carrier) {
            continue;
        }
        let Some(boundary) = result_boundaries.get(inserted) else {
            continue;
        };
        candidate_edges.extend(boundary);
        candidates.push((inserted, carrier, boundary));
    }
    if candidates.is_empty() {
        return Vec::new();
    }
    let preceding_faces = SlotLookup::new(&preceding.faces);
    let result_faces = SlotLookup::new(&result.faces);
    let preceding_carriers = KeyedRows::new(&preceding.face_surfaces);
    let result_face_loops = KeyedRows::new(&result.face_loops);
    let coedges = KeyedRows::new(&result.coedge_topology);

    let mut candidate_coedges: Vec<(i64, i64)> = Vec::new();
    let mut needed_result_loops = FastSet::<i64>::default();
    for row in &result.coedge_topology {
        if !candidate_edges.contains(&row.edge) {
            continue;
        }
        candidate_coedges.push((row.edge, row.coedge));
        if let Some(sole_row) = coedges.sole(row.coedge) {
            needed_result_loops.insert(sole_row.owner_loop);
        }
    }
    let result_loop_all_faces = scoped_owners(&result.face_loops, &needed_result_loops);
    let mut edge_owners = FastMap::<i64, Vec<Option<i64>>>::with_capacity_and_hasher(
        candidate_edges.len(),
        std::hash::BuildHasherDefault::default(),
    );
    let mut adjacent_faces = FastMap::<i64, Vec<i64>>::with_capacity_and_hasher(
        candidate_edges.len(),
        std::hash::BuildHasherDefault::default(),
    );
    let mut adjacent_set = FastSet::<i64>::default();
    for (edge, coedge) in candidate_coedges {
        let mut owner = None;
        if let Some(sole_row) = coedges.sole(coedge) {
            if let Some(faces) = result_loop_all_faces.get(&sole_row.owner_loop) {
                if faces.len() == 1 {
                    owner = Some(faces[0]);
                }
                for &face in faces {
                    if result_boundaries.contains(face) {
                        let entry = adjacent_faces.entry(edge).or_default();
                        if !entry.contains(&face) {
                            entry.push(face);
                        }
                        adjacent_set.insert(face);
                    }
                }
            }
        }
        edge_owners.entry(edge).or_default().push(owner);
    }

    let mut needed_prev_loops = FastSet::<i64>::default();
    let mut needed_carriers = FastSet::<i64>::default();
    for &face in &adjacent_set {
        for relation in result_face_loops.each(face) {
            needed_prev_loops.extend(relation.member_refs.iter().copied());
        }
        if !preceding_faces.contains(face) {
            if let Some(carrier) = result_carriers.sole(face).map(|row| row.carrier) {
                needed_carriers.insert(carrier);
            }
        }
    }
    let preceding_loop_all_faces = scoped_owners(&preceding.face_loops, &needed_prev_loops);
    let preceding_carrier_faces = if needed_carriers.is_empty() {
        FastMap::default()
    } else {
        unique_rows(
            preceding
                .face_surfaces
                .iter()
                .filter(|binding| {
                    needed_carriers.contains(&binding.carrier)
                        && preceding_faces.contains(binding.entity)
                })
                .map(|binding| (binding.carrier, binding.entity)),
        )
    };
    let loop_ancestry = |face: i64| -> Option<Vec<i64>> {
        result_face_loops
            .each(face)
            .flat_map(|relation| &relation.member_refs)
            .filter_map(|loop_slot| {
                let faces = preceding_loop_all_faces.get(loop_slot)?;
                if faces.len() == 1 {
                    Some(Some(faces[0]))
                } else {
                    Some(None)
                }
            })
            .collect()
    };

    let rows = [const { std::cell::OnceCell::new() }; 2];
    let preceding_rows = || rows[0].get_or_init(|| StateRows::new(preceding));
    let result_rows = || rows[1].get_or_init(|| StateRows::new(result));
    let mut selected = Vec::with_capacity(candidates.len());
    for (inserted, carrier, inserted_boundary) in candidates {
        let mut complete = inserted_boundary.iter().all(|edge| {
            edge_owners.get(edge).is_some_and(|owners| {
                owners.iter().any(|owner| *owner != Some(inserted))
                    && owners.iter().all(|owner| {
                        owner.is_some_and(|face| {
                            face == inserted || result_boundaries.contains(face)
                        })
                    })
            })
        });
        let mut supports = Vec::new();
        for face in inserted_boundary
            .iter()
            .filter_map(|edge| adjacent_faces.get(edge))
            .flatten()
            .copied()
            .filter(|face| *face != inserted)
        {
            let Some(carrier) = result_carriers.sole(face).map(|row| row.carrier) else {
                complete = false;
                continue;
            };
            let persists = preceding_faces.contains(face);
            let source = loop_ancestry(face).and_then(|ancestry| {
                let source = if persists {
                    preceding_carriers
                        .sole(face)
                        .map(|row| row.carrier)
                        .is_some_and(|before| {
                            before == carrier
                                || (!preceding_surfaces.contains(carrier)
                                    && super::blend_spine::same_surface(
                                        (preceding_rows(), before),
                                        (result_rows(), carrier),
                                    ))
                        })
                        .then_some(face)?
                } else if let Some(only) = preceding_carrier_faces.get(&carrier).copied().flatten()
                {
                    only
                } else {
                    let replaced = *ancestry.first()?;
                    (preceding_faces.contains(replaced)
                        && !result_faces.contains(replaced)
                        && preceding_carriers.sole(replaced).map(|row| row.carrier)
                            == Some(carrier))
                    .then_some(replaced)?
                };
                ancestry
                    .iter()
                    .all(|owner| *owner == source)
                    .then_some(source)
            });
            match source {
                Some(source) => supports.push(source),
                None if persists || preceding_surfaces.contains(carrier) => complete = false,
                None => {}
            }
        }
        supports.sort_unstable_by(Ord::cmp);
        supports.dedup();

        selected.push((inserted, carrier, supports, complete));
    }
    selected
}

pub(super) fn unique_face_carriers(topology: &AsmHistoricalTopology) -> FastMap<i64, Option<i64>> {
    unique_rows(
        topology
            .face_surfaces
            .iter()
            .map(|binding| (binding.entity, binding.carrier)),
    )
}

#[cfg(test)]
mod tests {
    use super::{treatment_face_supports, BoundaryEdges};
    use cadmpeg_f3d_native::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalRelation,
        AsmHistoricalTopology,
    };

    fn add_face(
        topology: &mut AsmHistoricalTopology,
        (face, carrier): (i64, i64),
        coedges: [(i64, i64); 2],
    ) {
        let owner_loop = face * 100;
        topology.faces.push(face);
        topology.surfaces.push(carrier);
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: face,
            carrier,
        });
        topology.face_loops.push(AsmHistoricalRelation {
            owner_ref: face,
            member_refs: vec![owner_loop],
        });
        topology.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: owner_loop,
            member_refs: coedges.map(|(coedge, _)| coedge).to_vec(),
        });
        for (coedge, edge) in coedges {
            topology.coedge_topology.push(AsmHistoricalCoedge {
                coedge,
                owner_loop,
                edge,
                next: coedge,
                previous: coedge,
                radial_next: coedge,
            });
        }
    }

    #[test]
    fn an_inserted_face_on_a_new_carrier_has_the_preceding_faces_around_it_as_supports() {
        let mut preceding = AsmHistoricalTopology::default();
        add_face(&mut preceding, (1, 10), [(1000, 500), (1001, 501)]);
        add_face(&mut preceding, (2, 20), [(2000, 500), (2001, 502)]);
        let mut result = preceding.clone();
        add_face(&mut result, (3, 30), [(3000, 501), (3001, 502)]);

        let supports = |inserted: &[i64], result: &AsmHistoricalTopology| {
            treatment_face_supports(inserted, result, &preceding, &BoundaryEdges::new(result))
        };
        assert_eq!(supports(&[1, 2, 3], &result), [(3, 30, vec![1, 2], true)]);
        assert!(supports(&[1, 2], &result).is_empty());

        result.coedge_topology.reverse();
        result.face_loops.reverse();
        assert_eq!(supports(&[3], &result), [(3, 30, vec![1, 2], true)]);

        let repeated = result.coedge_topology[0].clone();
        assert_eq!(repeated.edge, 502);
        result.coedge_topology.push(AsmHistoricalCoedge {
            coedge: 4000,
            ..repeated.clone()
        });
        result.coedge_topology.push(AsmHistoricalCoedge {
            coedge: 4000,
            ..repeated
        });
        assert_eq!(supports(&[3], &result), [(3, 30, vec![1, 2], false)]);
    }

    #[test]
    fn scoped_treatment_index_and_lazy_boundary_edges_match_full_scan() {
        let mut preceding = AsmHistoricalTopology::default();
        add_face(&mut preceding, (1, 10), [(1000, 500), (1001, 501)]);
        add_face(&mut preceding, (2, 20), [(2000, 500), (2001, 502)]);
        let mut result = preceding.clone();
        add_face(&mut result, (3, 30), [(3000, 501), (3001, 502)]);
        add_face(&mut result, (4, 40), [(4000, 502), (4001, 503)]);

        let lazy_boundaries = BoundaryEdges::new(&result);
        assert_eq!(lazy_boundaries.get(3), Some(&[501, 502][..]));
        assert_eq!(lazy_boundaries.shared(1, 3).collect::<Vec<_>>(), [501]);
        assert!(lazy_boundaries.get(999).is_none());

        let all_faces = result.faces.to_vec();
        let full = treatment_face_supports(&all_faces, &result, &preceding, &lazy_boundaries);
        let scoped = treatment_face_supports(&[3, 4], &result, &preceding, &lazy_boundaries);
        assert_eq!(scoped, full);
        assert!(treatment_face_supports(&[1, 2], &result, &preceding, &lazy_boundaries).is_empty());
        assert!(treatment_face_supports(&[], &result, &preceding, &lazy_boundaries).is_empty());

        let mut cache = crate::history::treatment_index::TreatmentCache::default();
        let idx = cache.get_for(&result, &preceding, &[3]);
        assert_eq!(idx.supports.get(&3), Some(&Some((30, vec![1, 2]))));
        assert!(!idx.supports.contains_key(&4));
        let idx = cache.get_for(&result, &preceding, &[1, 4]);
        assert_eq!(idx.supports.get(&1), Some(&None));
        assert!(idx.supports.get(&4).is_some_and(Option::is_some));
    }
}
