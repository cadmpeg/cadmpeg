// SPDX-License-Identifier: Apache-2.0
//! Edge treatment radius, edge, and face support candidates.

use super::body_closures::stable_ref;
use super::treatment_index::TreatmentCache;
use crate::history_records::{AsmHistoricalRelation, AsmHistoricalTopology};
use std::collections::{HashMap, HashSet};

type FastMap<K, V> = HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;
type FastSet<T> = HashSet<T, cadmpeg_ir::index::FastBuildHasher>;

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
    references: &[crate::records::dimensions::DesignRecipeReference],
    local_topology_references: Option<&[std::num::NonZeroU32]>,
) -> Result<Vec<Vec<cadmpeg_ir::ids::FaceId>>, cadmpeg_core::CodecError> {
    let mut selected = Vec::new();
    let mut append = |reference: &crate::records::dimensions::DesignRecipeReference| {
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
) -> Vec<crate::records::topology::edge_identity::DesignEdgeTreatmentRadiusCandidate> {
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

/// Flat CSR index mapping each face slot with a complete boundary to its
/// sorted, deduplicated slice of boundary edge slots.
pub(super) struct FaceBoundaryIndex {
    edges: Vec<i64>,
    ranges: FastMap<i64, std::ops::Range<usize>>,
}

impl FaceBoundaryIndex {
    /// Builds a flat boundary edge index for `topology`.
    pub(super) fn new(topology: &AsmHistoricalTopology) -> Self {
        fn unique_relations(
            relations: &crate::history_records::SharedVec<AsmHistoricalRelation>,
        ) -> FastMap<i64, Option<&[i64]>> {
            let mut out = FastMap::with_capacity_and_hasher(
                relations.len(),
                std::hash::BuildHasherDefault::default(),
            );
            for relation in relations {
                out.entry(relation.owner_ref)
                    .and_modify(|members| *members = None)
                    .or_insert(Some(relation.member_refs.as_slice()));
            }
            out
        }
        let face_loops = unique_relations(&topology.face_loops);
        let loop_coedges = unique_relations(&topology.loop_coedges);
        let mut coedge_edges = FastMap::with_capacity_and_hasher(
            topology.coedge_topology.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for coedge in &topology.coedge_topology {
            coedge_edges
                .entry(coedge.coedge)
                .and_modify(|edge| *edge = None)
                .or_insert(Some(coedge.edge));
        }
        let mut edges = Vec::with_capacity(topology.coedge_topology.len());
        let mut ranges = FastMap::with_capacity_and_hasher(
            topology.faces.len(),
            std::hash::BuildHasherDefault::default(),
        );
        'faces: for &face in &topology.faces {
            let Some(loops) = face_loops.get(&face).copied().flatten() else {
                continue;
            };
            let start = edges.len();
            for loop_slot in loops {
                let Some(coedges) = loop_coedges.get(loop_slot).copied().flatten() else {
                    edges.truncate(start);
                    continue 'faces;
                };
                for coedge in coedges {
                    let Some(edge) = coedge_edges.get(coedge).copied().flatten() else {
                        edges.truncate(start);
                        continue 'faces;
                    };
                    edges.push(edge);
                }
            }
            let slice = &mut edges[start..];
            slice.sort_unstable();
            let mut unique_len = 0_usize;
            for idx in 0..slice.len() {
                if unique_len == 0 || slice[idx] != slice[unique_len - 1] {
                    slice[unique_len] = slice[idx];
                    unique_len += 1;
                }
            }
            let end = start + unique_len;
            edges.truncate(end);
            ranges.insert(face, start..end);
        }
        Self { edges, ranges }
    }

    #[inline]
    pub(super) fn get(&self, face: i64) -> Option<&[i64]> {
        let range = self.ranges.get(&face)?;
        self.edges.get(range.clone())
    }

    #[inline]
    pub(super) fn contains_key(&self, face: i64) -> bool {
        self.ranges.contains_key(&face)
    }

    fn iter(&self) -> impl Iterator<Item = (i64, &[i64])> {
        self.ranges
            .iter()
            .map(|(&face, range)| (face, &self.edges[range.clone()]))
    }
}

fn for_each_common_edge(left: &[i64], right: &[i64], mut visit: impl FnMut(i64)) {
    let (mut i, mut j) = (0_usize, 0_usize);
    while i < left.len() && j < right.len() {
        match left[i].cmp(&right[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                visit(left[i]);
                i += 1;
                j += 1;
            }
        }
    }
}

pub(super) fn treatment_edge_candidates<'a>(
    result_candidate_faces: Option<&[cadmpeg_ir::ids::FaceId]>,
    inserted_faces: &[i64],
    result: &'a AsmHistoricalTopology,
    preceding: &'a AsmHistoricalTopology,
    deleted_edges: &[i64],
    treatment_cache: &mut TreatmentCache<'a>,
) -> (
    Vec<crate::records::topology::edge_identity::DesignEdgeTreatmentRadiusCandidate>,
    Vec<i64>,
) {
    let index = treatment_cache.get(result, preceding);
    let result_boundaries = &index.result_boundaries;
    let preceding_boundaries = &index.preceding_boundaries;
    let mut deleted_edge_set = FastSet::with_capacity_and_hasher(
        deleted_edges.len(),
        std::hash::BuildHasherDefault::default(),
    );
    for edge in deleted_edges {
        deleted_edge_set.insert(*edge);
    }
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
        let Some((carrier, supports)) = index.supports.get(inserted) else {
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
        for (ordinal, left) in supports.iter().enumerate() {
            let Some(left_edges) = preceding_boundaries.get(*left) else {
                continue;
            };
            for right in supports.iter().skip(ordinal + 1) {
                let Some(right_edges) = preceding_boundaries.get(*right) else {
                    continue;
                };

                for_each_common_edge(left_edges, right_edges, |edge| {
                    if deleted_edge_set.contains(&edge)
                        && index.spines.get(carrier).is_none_or(|spine| {
                            spine.admits(super::blend_spine::edge_geometry_for(preceding, edge))
                        })
                    {
                        transitions_out.push(edge);
                        if let Some(radius) = radius {
                            radii_out.push(
                                crate::records::topology::edge_identity::DesignEdgeTreatmentRadiusCandidate {
                                    edge_slot: edge,
                                    radius,
                                },
                            );
                        }
                    }
                });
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

pub(super) fn treatment_face_supports_indexed(
    inserted_faces: &[i64],
    result: &AsmHistoricalTopology,
    preceding: &AsmHistoricalTopology,
    result_boundaries: &FaceBoundaryIndex,
) -> Vec<(i64, i64, Vec<i64>, bool)> {
    let mut preceding_surfaces = FastSet::with_capacity_and_hasher(
        preceding.surfaces.len(),
        std::hash::BuildHasherDefault::default(),
    );
    for surface in &preceding.surfaces {
        preceding_surfaces.insert(*surface);
    }
    let result_carriers = unique_face_carriers(result);
    let mut candidates = Vec::new();
    let mut candidate_edges = FastSet::default();
    for inserted in inserted_faces.iter().copied() {
        let Some(carrier) = result_carriers.get(&inserted).copied().flatten() else {
            continue;
        };
        if preceding_surfaces.contains(&carrier) {
            continue;
        }
        let Some(inserted_boundary) = result_boundaries.get(inserted) else {
            continue;
        };
        candidate_edges.extend(inserted_boundary.iter().copied());
        candidates.push((inserted, carrier, inserted_boundary));
    }
    if candidates.is_empty() {
        return Vec::new();
    }
    let mut preceding_faces = FastSet::with_capacity_and_hasher(
        preceding.faces.len(),
        std::hash::BuildHasherDefault::default(),
    );
    for face in &preceding.faces {
        preceding_faces.insert(*face);
    }
    let preceding_carriers = unique_face_carriers(preceding);
    let preceding_carrier_faces = unique_carrier_faces(preceding, &preceding_faces);
    let mut result_faces = FastSet::with_capacity_and_hasher(
        result.faces.len(),
        std::hash::BuildHasherDefault::default(),
    );
    result_faces.extend(result.faces.iter().copied());
    let removed_faces = preceding_faces
        .iter()
        .copied()
        .filter(|face| !result_faces.contains(face))
        .collect::<FastSet<_>>();
    let mut preceding_loop_faces = FastMap::<i64, Option<i64>>::with_capacity_and_hasher(
        preceding.face_loops.len(),
        std::hash::BuildHasherDefault::default(),
    );
    for relation in &preceding.face_loops {
        for loop_slot in &relation.member_refs {
            preceding_loop_faces
                .entry(*loop_slot)
                .and_modify(|face| *face = None)
                .or_insert(Some(relation.owner_ref));
        }
    }
    let mut result_face_loops = FastMap::<i64, Vec<i64>>::with_capacity_and_hasher(
        result.face_loops.len(),
        std::hash::BuildHasherDefault::default(),
    );
    for relation in &result.face_loops {
        result_face_loops
            .entry(relation.owner_ref)
            .or_default()
            .extend(&relation.member_refs);
    }
    let loop_ancestry = |face: i64| -> Option<Vec<i64>> {
        result_face_loops
            .get(&face)
            .map_or(Some(Vec::new()), |loops| {
                loops
                    .iter()
                    .filter_map(|loop_slot| preceding_loop_faces.get(loop_slot).copied())
                    .collect()
            })
    };
    let mut adjacent_faces = FastMap::<i64, Vec<i64>>::with_capacity_and_hasher(
        candidate_edges.len(),
        std::hash::BuildHasherDefault::default(),
    );
    for (face, edges) in result_boundaries.iter() {
        for &edge in edges {
            if candidate_edges.contains(&edge) {
                adjacent_faces.entry(edge).or_default().push(face);
            }
        }
    }
    let mut loop_faces = FastMap::<i64, Option<i64>>::with_capacity_and_hasher(
        result.face_loops.len(),
        std::hash::BuildHasherDefault::default(),
    );
    for relation in &result.face_loops {
        for loop_slot in &relation.member_refs {
            loop_faces
                .entry(*loop_slot)
                .and_modify(|face| *face = None)
                .or_insert(Some(relation.owner_ref));
        }
    }
    let coedges_sorted = result.coedge_topology.is_sorted_by_primary_key();
    let coedge_loops = (!coedges_sorted).then(|| {
        let mut map = FastMap::<i64, Option<i64>>::with_capacity_and_hasher(
            result.coedge_topology.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for row in &result.coedge_topology {
            map.entry(row.coedge)
                .and_modify(|owner| *owner = None)
                .or_insert(Some(row.owner_loop));
        }
        map
    });
    let mut edge_owners = FastMap::<i64, Vec<Option<i64>>>::with_capacity_and_hasher(
        candidate_edges.len(),
        std::hash::BuildHasherDefault::default(),
    );
    for row in &result.coedge_topology {
        if !candidate_edges.contains(&row.edge) {
            continue;
        }
        let owner_loop = if let Some(map) = &coedge_loops {
            map.get(&row.coedge).copied().flatten()
        } else {
            let idx = result
                .coedge_topology
                .partition_point(|r| r.coedge < row.coedge);
            let unique = result
                .coedge_topology
                .get(idx)
                .is_some_and(|r| r.coedge == row.coedge)
                && result
                    .coedge_topology
                    .get(idx + 1)
                    .is_none_or(|next| next.coedge != row.coedge);
            unique.then_some(row.owner_loop)
        };
        let owner = owner_loop.and_then(|loop_slot| loop_faces.get(&loop_slot).copied().flatten());
        edge_owners.entry(row.edge).or_default().push(owner);
    }
    let mut selected = Vec::with_capacity(candidates.len());
    for (inserted, carrier, inserted_boundary) in candidates {
        let mut complete = inserted_boundary.iter().all(|edge| {
            edge_owners.get(edge).is_some_and(|owners| {
                owners.iter().any(|owner| *owner != Some(inserted))
                    && owners.iter().all(|owner| {
                        owner.is_some_and(|face| {
                            face == inserted || result_boundaries.contains_key(face)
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
            let Some(carrier) = result_carriers.get(&face).copied().flatten() else {
                complete = false;
                continue;
            };
            let persists = preceding_faces.contains(&face);
            let source = loop_ancestry(face).and_then(|ancestry| {
                let source = if persists {
                    preceding_carriers
                        .get(&face)
                        .copied()
                        .flatten()
                        .is_some_and(|before| {
                            before == carrier
                                || (!preceding_surfaces.contains(&carrier)
                                    && super::blend_spine::same_surface(
                                        (preceding, before),
                                        (result, carrier),
                                    ))
                        })
                        .then_some(face)?
                } else if let Some(only) = preceding_carrier_faces.get(&carrier).copied().flatten()
                {
                    only
                } else {
                    let replaced = *ancestry.first()?;
                    (removed_faces.contains(&replaced)
                        && preceding_carriers.get(&replaced).copied().flatten() == Some(carrier))
                    .then_some(replaced)?
                };
                ancestry
                    .iter()
                    .all(|owner| *owner == source)
                    .then_some(source)
            });
            match source {
                Some(source) => supports.push(source),
                None if persists || preceding_surfaces.contains(&carrier) => complete = false,
                None => {}
            }
        }
        supports.sort_unstable_by(Ord::cmp);
        supports.dedup();
        selected.push((inserted, carrier, supports, complete));
    }
    selected
}

pub(super) fn treatment_face_supports(
    inserted_faces: &[i64],
    result: &AsmHistoricalTopology,
    preceding: &AsmHistoricalTopology,
    result_boundaries: &FastMap<i64, FastSet<i64>>,
) -> Vec<(i64, i64, Vec<i64>, bool)> {
    let mut preceding_faces = FastSet::default();
    for face in &preceding.faces {
        preceding_faces.insert(*face);
    }
    let mut preceding_surfaces = FastSet::default();
    for surface in &preceding.surfaces {
        preceding_surfaces.insert(*surface);
    }
    let result_carriers = unique_face_carriers(result);
    let preceding_carriers = unique_face_carriers(preceding);
    let preceding_carrier_faces = unique_carrier_faces(preceding, &preceding_faces);
    let result_faces = result.faces.iter().copied().collect::<FastSet<_>>();
    let removed_faces = preceding_faces
        .iter()
        .copied()
        .filter(|face| !result_faces.contains(face))
        .collect::<FastSet<_>>();
    let mut preceding_loop_faces = FastMap::<i64, Option<i64>>::default();
    for relation in &preceding.face_loops {
        for loop_slot in &relation.member_refs {
            preceding_loop_faces
                .entry(*loop_slot)
                .and_modify(|face| *face = None)
                .or_insert(Some(relation.owner_ref));
        }
    }
    let mut result_face_loops = FastMap::<i64, Vec<i64>>::default();
    for relation in &result.face_loops {
        result_face_loops
            .entry(relation.owner_ref)
            .or_default()
            .extend(&relation.member_refs);
    }
    // The preceding owner of each loop of a result face that a preceding face
    // owned; `None` when a loop had two preceding owners.
    let loop_ancestry = |face: i64| -> Option<Vec<i64>> {
        result_face_loops
            .get(&face)
            .map_or(Some(Vec::new()), |loops| {
                loops
                    .iter()
                    .filter_map(|loop_slot| preceding_loop_faces.get(loop_slot).copied())
                    .collect()
            })
    };
    let mut adjacent_faces = FastMap::<i64, Vec<i64>>::default();
    for (face, edges) in result_boundaries {
        for edge in edges {
            adjacent_faces.entry(*edge).or_default().push(*face);
        }
    }
    // The face that owns each coedge of a result edge, through its loop, or
    // `None` when the coedge or its loop has no single owner.
    let mut loop_faces = FastMap::<i64, Option<i64>>::default();
    for relation in &result.face_loops {
        for loop_slot in &relation.member_refs {
            loop_faces
                .entry(*loop_slot)
                .and_modify(|face| *face = None)
                .or_insert(Some(relation.owner_ref));
        }
    }
    let mut coedge_loops = FastMap::<i64, Option<i64>>::default();
    for row in &result.coedge_topology {
        coedge_loops
            .entry(row.coedge)
            .and_modify(|owner| *owner = None)
            .or_insert(Some(row.owner_loop));
    }
    let mut edge_owners = FastMap::<i64, Vec<Option<i64>>>::default();
    for row in &result.coedge_topology {
        let owner = coedge_loops
            .get(&row.coedge)
            .copied()
            .flatten()
            .and_then(|loop_slot| loop_faces.get(&loop_slot).copied().flatten());
        edge_owners.entry(row.edge).or_default().push(owner);
    }
    let mut selected = Vec::new();
    for inserted in inserted_faces.iter().copied() {
        let Some(carrier) = result_carriers.get(&inserted).copied().flatten() else {
            continue;
        };
        if preceding_surfaces.contains(&carrier) {
            continue;
        }
        let Some(inserted_boundary) = result_boundaries.get(&inserted) else {
            continue;
        };
        // An adjacent face on a preceding carrier, or without one carrier, that
        // maps to no single preceding face leaves the supports incomplete, and
        // so does a boundary edge with no other face, or with a coedge whose
        // owner face is unknown or has no rebuilt boundary.
        let mut complete = inserted_boundary.iter().all(|edge| {
            edge_owners.get(edge).is_some_and(|owners| {
                owners.iter().any(|owner| *owner != Some(inserted))
                    && owners.iter().all(|owner| {
                        owner.is_some_and(|face| {
                            face == inserted || result_boundaries.contains_key(&face)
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
            let Some(carrier) = result_carriers.get(&face).copied().flatten() else {
                complete = false;
                continue;
            };
            let persists = preceding_faces.contains(&face);
            let source = loop_ancestry(face).and_then(|ancestry| {
                let source = if persists {
                    // A persisting face whose carrier the transition recorded
                    // again with the same geometry keeps its support role.
                    preceding_carriers
                        .get(&face)
                        .copied()
                        .flatten()
                        .is_some_and(|before| {
                            before == carrier
                                || (!preceding_surfaces.contains(&carrier)
                                    && super::blend_spine::same_surface(
                                        (preceding, before),
                                        (result, carrier),
                                    ))
                        })
                        .then_some(face)?
                } else if let Some(only) = preceding_carrier_faces.get(&carrier).copied().flatten()
                {
                    only
                } else {
                    // A face that replaces a removed face keeps one of its loops.
                    let replaced = *ancestry.first()?;
                    (removed_faces.contains(&replaced)
                        && preceding_carriers.get(&replaced).copied().flatten() == Some(carrier))
                    .then_some(replaced)?
                };
                ancestry
                    .iter()
                    .all(|owner| *owner == source)
                    .then_some(source)
            });
            match source {
                Some(source) => supports.push(source),
                // A face new to the transition on a new carrier is another
                // blend, not a support.
                None if persists || preceding_surfaces.contains(&carrier) => complete = false,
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
    let mut out = FastMap::with_capacity_and_hasher(
        topology.face_surfaces.len(),
        std::hash::BuildHasherDefault::default(),
    );
    for binding in &topology.face_surfaces {
        out.entry(binding.entity)
            .and_modify(|carrier| *carrier = None)
            .or_insert(Some(binding.carrier));
    }
    out
}

pub(super) fn unique_carrier_faces(
    topology: &AsmHistoricalTopology,
    included_faces: &FastSet<i64>,
) -> FastMap<i64, Option<i64>> {
    let mut out = FastMap::with_capacity_and_hasher(
        included_faces.len(),
        std::hash::BuildHasherDefault::default(),
    );
    for binding in &topology.face_surfaces {
        if !included_faces.contains(&binding.entity) {
            continue;
        }
        out.entry(binding.carrier)
            .and_modify(|face| *face = None)
            .or_insert(Some(binding.entity));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalCurveAxis,
        AsmHistoricalEdgeSample, AsmHistoricalOptionalCarrierBinding,
    };
    use cadmpeg_ir::math::{Point3, Vector3};

    #[test]
    fn indexed_boundary_and_supports_match_reference_paths() {
        let preceding = AsmHistoricalTopology {
            faces: vec![1, 2].into(),
            surfaces: vec![10, 20].into(),
            face_surfaces: vec![
                AsmHistoricalCarrierBinding {
                    entity: 1,
                    carrier: 10,
                },
                AsmHistoricalCarrierBinding {
                    entity: 2,
                    carrier: 20,
                },
            ]
            .into(),
            face_loops: vec![
                AsmHistoricalRelation {
                    owner_ref: 1,
                    member_refs: vec![100],
                },
                AsmHistoricalRelation {
                    owner_ref: 2,
                    member_refs: vec![200],
                },
            ]
            .into(),
            loop_coedges: vec![
                AsmHistoricalRelation {
                    owner_ref: 100,
                    member_refs: vec![1000, 1001],
                },
                AsmHistoricalRelation {
                    owner_ref: 200,
                    member_refs: vec![2000, 2001],
                },
            ]
            .into(),
            coedge_topology: vec![
                AsmHistoricalCoedge {
                    coedge: 1000,
                    owner_loop: 100,
                    edge: 500,
                    next: 1001,
                    previous: 1001,
                    radial_next: 2000,
                },
                AsmHistoricalCoedge {
                    coedge: 1001,
                    owner_loop: 100,
                    edge: 501,
                    next: 1000,
                    previous: 1000,
                    radial_next: 3000,
                },
                AsmHistoricalCoedge {
                    coedge: 2000,
                    owner_loop: 200,
                    edge: 500,
                    next: 2001,
                    previous: 2001,
                    radial_next: 1000,
                },
                AsmHistoricalCoedge {
                    coedge: 2001,
                    owner_loop: 200,
                    edge: 502,
                    next: 2000,
                    previous: 2000,
                    radial_next: 3001,
                },
            ]
            .into(),
            ..AsmHistoricalTopology::default()
        };

        let mut result = preceding.clone();
        result.faces.push(3);
        result.surfaces.push(30);
        result.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: 3,
            carrier: 30,
        });
        result.face_loops.push(AsmHistoricalRelation {
            owner_ref: 3,
            member_refs: vec![300],
        });
        result.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: 300,
            member_refs: vec![3000, 3001],
        });
        result.coedge_topology.extend([
            AsmHistoricalCoedge {
                coedge: 3000,
                owner_loop: 300,
                edge: 501,
                next: 3001,
                previous: 3001,
                radial_next: 1001,
            },
            AsmHistoricalCoedge {
                coedge: 3001,
                owner_loop: 300,
                edge: 502,
                next: 3000,
                previous: 3000,
                radial_next: 2001,
            },
        ]);

        let ref_bounds = crate::history::topology_cache::complete_face_boundaries(&result);
        let flat_bounds = FaceBoundaryIndex::new(&result);
        for face in [1, 2, 3, 99] {
            let expected = ref_bounds.get(&face).map(|set| {
                let mut v = set.iter().copied().collect::<Vec<_>>();
                v.sort_unstable();
                v
            });
            assert_eq!(flat_bounds.get(face).map(<[i64]>::to_vec), expected);
            assert_eq!(
                flat_bounds.contains_key(face),
                ref_bounds.contains_key(&face)
            );
        }

        // Non-empty new-carrier candidate path.
        let result_faces = result.faces.to_vec();
        assert_eq!(
            treatment_face_supports_indexed(&result_faces, &result, &preceding, &flat_bounds),
            treatment_face_supports(&result_faces, &result, &preceding, &ref_bounds),
        );
        // Empty new-carrier early exit path.
        assert_eq!(
            treatment_face_supports_indexed(&[1, 2], &result, &preceding, &flat_bounds),
            treatment_face_supports(&[1, 2], &result, &preceding, &ref_bounds),
        );
    }

    #[test]
    fn edge_geometry_for_matches_sorted_and_unsorted_tables() {
        let mut sorted = AsmHistoricalTopology {
            edges: vec![10, 20, 30].into(),
            edge_curves: vec![
                AsmHistoricalOptionalCarrierBinding {
                    entity: 10,
                    carrier: Some(100),
                },
                AsmHistoricalOptionalCarrierBinding {
                    entity: 20,
                    carrier: Some(200),
                },
                AsmHistoricalOptionalCarrierBinding {
                    entity: 20,
                    carrier: Some(201),
                },
            ]
            .into(),
            curve_axes: vec![
                AsmHistoricalCurveAxis {
                    curve: 100,
                    origin: Point3::new(1.0, 2.0, 3.0),
                    direction: Vector3::new(0.0, 0.0, 1.0),
                },
                AsmHistoricalCurveAxis {
                    curve: 200,
                    origin: Point3::new(4.0, 5.0, 6.0),
                    direction: Vector3::new(1.0, 0.0, 0.0),
                },
            ]
            .into(),
            edge_samples: vec![
                AsmHistoricalEdgeSample::new(
                    10,
                    Point3::new(0.0, 0.0, 0.0),
                    Some(Vector3::new(0.0, 1.0, 0.0)),
                    None,
                    None,
                ),
                AsmHistoricalEdgeSample::new(
                    30,
                    Point3::new(1.0, 0.0, 0.0),
                    Some(Vector3::new(1.0, 0.0, 0.0)),
                    None,
                    None,
                ),
            ]
            .into(),
            ..AsmHistoricalTopology::default()
        };
        let mut unsorted = sorted.clone();
        unsorted.edge_curves.reverse();
        unsorted.curve_axes.reverse();
        unsorted.edge_samples.reverse();
        assert!(sorted.edge_curves.is_sorted_by_primary_key());
        assert!(!unsorted.edge_curves.is_sorted_by_primary_key());

        let ref_map = super::super::blend_spine::edge_geometry(&sorted);
        for edge in [10, 20, 30, 40] {
            let expected = ref_map.get(&edge).copied().unwrap_or_default();
            assert_eq!(
                super::super::blend_spine::edge_geometry_for(&sorted, edge),
                expected
            );
            assert_eq!(
                super::super::blend_spine::edge_geometry_for(&unsorted, edge),
                expected
            );
        }
        // Keep `sorted` mutated guard unused warning away.
        sorted.edge_curves.clear();
        assert!(super::super::blend_spine::edge_geometry_for(&sorted, 10)
            .axis
            .is_none());
    }
}
