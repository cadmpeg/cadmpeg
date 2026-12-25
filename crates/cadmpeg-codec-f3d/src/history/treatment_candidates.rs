// SPDX-License-Identifier: Apache-2.0
//! Edge treatment radius, edge, and face support candidates.

use super::body_closures::stable_ref;
use super::topology_cache::BoundaryEdges;
use super::topology_rows::sole_owners;
use super::treatment_index::TreatmentCache;
use crate::history_records::fast_map::{FastMap, FastSet};
use crate::history_records::keyed_rows::{unique_rows, KeyedRows};
use crate::history_records::surface_rows::StateRows;
use crate::history_records::AsmHistoricalTopology;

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
        for (_, edge) in shared_support_edges(supports, preceding_boundaries) {
            let admitted = deleted_edge_set.contains(&edge)
                && index
                    .spines
                    .get(carrier)
                    .is_none_or(|spine| spine.admits(index.preceding_edges.geometry(edge)));
            if !admitted {
                continue;
            }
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

/// Each edge that two of `supports` share, after those two supports, in the
/// order of `supports`. `boundaries` holds the edges of the faces of the input
/// state; a support that it lacks shares no edge.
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

/// Each of `inserted_faces` on a carrier that the preceding state lacks, with
/// that carrier, its support faces in the preceding state, and whether the
/// supports are complete.
pub(super) fn treatment_face_supports(
    inserted_faces: &[i64],
    result: &AsmHistoricalTopology,
    preceding: &AsmHistoricalTopology,
    result_boundaries: &BoundaryEdges,
) -> Vec<(i64, i64, Vec<i64>, bool)> {
    let preceding_surfaces = preceding.surfaces.iter().copied().collect::<FastSet<_>>();
    let result_carriers = unique_face_carriers(result);
    let mut candidates = Vec::new();
    let mut candidate_edges = FastSet::<i64>::default();
    for &inserted in inserted_faces {
        let Some(carrier) = result_carriers.get(&inserted).copied().flatten() else {
            continue;
        };
        if preceding_surfaces.contains(&carrier) {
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
    let preceding_faces = preceding.faces.iter().copied().collect::<FastSet<_>>();
    let preceding_carriers = unique_face_carriers(preceding);
    let preceding_carrier_faces = unique_carrier_faces(preceding, &preceding_faces);
    let result_faces = result.faces.iter().copied().collect::<FastSet<_>>();
    let removed_faces = preceding_faces
        .iter()
        .copied()
        .filter(|face| !result_faces.contains(face))
        .collect::<FastSet<_>>();
    let preceding_loop_faces = sole_owners(&preceding.face_loops);
    let result_face_loops = KeyedRows::new(&result.face_loops);
    // The preceding owner of each loop of a result face that a preceding face
    // owned; `None` when a loop had two preceding owners.
    let loop_ancestry = |face: i64| -> Option<Vec<i64>> {
        result_face_loops
            .each(face)
            .flat_map(|relation| &relation.member_refs)
            .filter_map(|loop_slot| preceding_loop_faces.get(loop_slot).copied())
            .collect()
    };
    let mut adjacent_faces = FastMap::<i64, Vec<i64>>::with_capacity_and_hasher(
        candidate_edges.len(),
        std::hash::BuildHasherDefault::default(),
    );
    for (face, edges) in result_boundaries.iter() {
        for edge in edges {
            if candidate_edges.contains(edge) {
                adjacent_faces.entry(*edge).or_default().push(face);
            }
        }
    }
    // The face that owns each coedge of a candidate edge, through its loop, or
    // `None` when the coedge or its loop has no single owner.
    let loop_faces = sole_owners(&result.face_loops);
    let coedges = KeyedRows::new(&result.coedge_topology);
    let mut edge_owners = FastMap::<i64, Vec<Option<i64>>>::with_capacity_and_hasher(
        candidate_edges.len(),
        std::hash::BuildHasherDefault::default(),
    );
    for row in &result.coedge_topology {
        if !candidate_edges.contains(&row.edge) {
            continue;
        }
        let owner = coedges
            .sole(row.coedge)
            .and_then(|row| loop_faces.get(&row.owner_loop).copied().flatten());
        edge_owners.entry(row.edge).or_default().push(owner);
    }
    let rows = [const { std::cell::OnceCell::new() }; 2];
    let preceding_rows = || rows[0].get_or_init(|| StateRows::new(preceding));
    let result_rows = || rows[1].get_or_init(|| StateRows::new(result));
    let mut selected = Vec::with_capacity(candidates.len());
    for (inserted, carrier, inserted_boundary) in candidates {
        // An adjacent face on a preceding carrier, or without one carrier, that
        // maps to no single preceding face leaves the supports incomplete, and
        // so does a boundary edge with no other face, or with a coedge whose
        // owner face is unknown or has no rebuilt boundary.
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
                                        (preceding_rows(), before),
                                        (result_rows(), carrier),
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
    unique_rows(
        topology
            .face_surfaces
            .iter()
            .map(|binding| (binding.entity, binding.carrier)),
    )
}

fn unique_carrier_faces(
    topology: &AsmHistoricalTopology,
    included_faces: &FastSet<i64>,
) -> FastMap<i64, Option<i64>> {
    unique_rows(
        topology
            .face_surfaces
            .iter()
            .filter(|binding| included_faces.contains(&binding.entity))
            .map(|binding| (binding.carrier, binding.entity)),
    )
}

#[cfg(test)]
mod tests {
    use super::{treatment_face_supports, BoundaryEdges};
    use crate::history_records::{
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

        // The owner of a coedge that two rows name is not known.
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
}
