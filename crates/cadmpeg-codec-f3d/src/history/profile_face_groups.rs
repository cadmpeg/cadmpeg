// SPDX-License-Identifier: Apache-2.0
//! Profile face group cardinality.

use super::face_boundaries::{face_changes_across_state_chain, face_delta_across_state_chain};
use super::face_operand_history::historical_face_id;
use super::topology_rows::{surface_of_face, FacePlanes};
use crate::design::scope_histories::HistoryDraft;
use crate::design::scope_members::{OperandPlaces, ScopeGroups};
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::states::{histories_of_scope, scope_state_pair};
use cadmpeg_f3d_native::history_records::{AsmHistoricalTopology, AsmHistory};

pub(super) fn bind_profile_face_group_cardinality(
    decode: &cadmpeg_core::decode::DecodeContext<'_>,
    operands: &mut [cadmpeg_f3d_native::records::topology::face::DesignFaceOperand],
    scopes: &[cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
    operand_groups: &[cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
    histories: &[AsmHistory],
    scope_histories: &HistoryDraft,
    withdrawals: &mut super::fallback_face::Withdrawals,
) -> Result<(), cadmpeg_core::CodecError> {
    let scope_groups = ScopeGroups::of(operand_groups);
    let places = OperandPlaces::of(operands);
    for scope in scopes {
        let histories = histories_of_scope(scope_histories.of(&scope.id), histories);
        if histories.is_empty() {
            continue;
        }
        let Some(profile_groups) =
            crate::design::face_resolve::extrude_profile_group_roots(decode, scope, &scope_groups)?
        else {
            continue;
        };
        for group in profile_groups {
            let Some(indices) = crate::design::face_resolve::extrude_profile_group_operand_indices(
                decode,
                group,
                &scope_groups,
                &places.list(operands),
            )?
            else {
                continue;
            };
            if group.members().len() != indices.len()
                || indices.iter().any(|index| {
                    let operand = &operands[*index];
                    !operand.resolved_face_slots.is_empty()
                        || operand.resolved_active_face.is_some()
                })
            {
                continue;
            }
            let Some((history, state, previous)) = scope_state_pair(scope, histories) else {
                continue;
            };
            let previous_state_id = previous.state_id;
            let changed_faces = face_changes_across_state_chain(history, state, previous_state_id);
            let (Some(topology), Some(changed_faces)) = (history.topology(previous), changed_faces)
            else {
                continue;
            };
            let paired_aggregate = crate::design::face_resolve::is_paired_extrude_profile_aggregate(
                group,
                &scope_groups,
                &places.list(operands),
            );
            let faces =
                if paired_aggregate {
                    if let Some(transition) = state.transition.as_ref().filter(|transition| {
                        transition.previous_state_id == Some(previous_state_id)
                    }) {
                        let mut preceding_faces = FastSet::default();
                        for face in &topology.faces {
                            preceding_faces.insert(*face);
                        }
                        let mut deleted = transition.topology.faces.deleted.clone();
                        deleted.sort_unstable_by(Ord::cmp);
                        deleted.dedup();
                        (deleted.len() == group.members().len()
                            && deleted.len() == transition.topology.faces.deleted.len()
                            && deleted.iter().all(|face| {
                                preceding_faces.contains(face)
                                    && surface_of_face(&topology, *face).is_some()
                            }))
                        .then_some(deleted)
                    } else {
                        None
                    }
                } else {
                    profile_face_group_cardinality_candidates(
                        &topology,
                        &changed_faces,
                        group.members().len(),
                    )
                };
            let Some(faces) = faces else {
                continue;
            };
            let deleted = face_delta_across_state_chain(history, state, previous_state_id)
                .map(|delta| delta.deleted)
                .unwrap_or_default();
            let mut topology_queries = super::topology_cache::TopologyQueryCache::default();
            let pairs: Vec<_> = indices
                .iter()
                .map(|index| &operands[*index])
                .zip(faces.iter().copied())
                .collect();
            if !withdrawals.admits_pairs(&pairs, &topology, &mut topology_queries) {
                withdrawals.refuse(
                    ("Extrude profile group", &group.id),
                    &format!("faces {faces:?} in stable face-slot member order"),
                    "profile-group carrier rule",
                );
                continue;
            }
            if indices.len() > 1 {
                withdrawals.losses.push(
                    crate::loss::F3dLossCode::FeatureExtrudeProfileFaceOrderAssumed.note(format!(
                        "Extrude profile group {}: its {} unresolved members take the faces {faces:?} in ascending face-slot order without evidence pairing each member to its face.",
                        group.id,
                        indices.len()
                    )).about(&group.id),
                );
            }
            for (index, face) in indices.into_iter().zip(faces) {
                let face_id = historical_face_id(face)?;
                let preceding_id = face_id.clone();
                operands[index].preceding_candidate_faces =
                    std::iter::once(preceding_id).collect::<Vec<_>>();
                operands[index].changed_candidate_faces =
                    std::iter::once(face_id).collect::<Vec<_>>();
                operands[index].resolved_face_slots = vec![face];
                if deleted.contains(&face) {
                    withdrawals
                        .unnamed_faces
                        .insert(operands[index].id.clone(), face);
                }
            }
        }
    }
    Ok(())
}

pub(super) fn profile_face_group_cardinality_candidates(
    topology: &AsmHistoricalTopology,
    changed_faces: &FastSet<i64>,
    member_count: usize,
) -> Option<Vec<i64>> {
    let preceding_faces = cadmpeg_f3d_native::history_records::FamilySlots::new(&topology.faces);
    let surfaces = FacePlanes::new(topology);
    let mut faces_by_carrier = FastMap::<i64, Vec<i64>>::default();
    for face in changed_faces
        .iter()
        .copied()
        .filter(|face| preceding_faces.contains(*face))
    {
        if let Some(carrier) = surfaces.surface(face) {
            faces_by_carrier.entry(carrier).or_default().push(face);
        }
    }
    let mut candidates = faces_by_carrier
        .into_values()
        .filter(|faces| faces.len() == member_count);
    let mut faces = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    faces.sort_unstable_by(Ord::cmp);
    faces.dedup();
    (faces.len() == member_count).then_some(faces)
}
