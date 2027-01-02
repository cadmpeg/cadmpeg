// SPDX-License-Identifier: Apache-2.0
//! Select the faces of an Extrude profile by the names that the recipes of its
//! members store for them.

use crate::design::scope_histories::ScopeHistories;
use cadmpeg_core::decode::insert_unique;
use std::collections::{BTreeSet, HashSet};

use cadmpeg_core::decode::{BudgetExhausted, DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::{withdraw, LossNote};

use super::extrude_target::share_plane;
use super::face_operand_history::{earlier_feature_face, FaceNames, OwnNameFace};
use super::face_recipe::own_name::{deleted_face_with_every_name, faces_with_full_name};
use super::face_recipe::{FaceRecipeIndex, MAX_FACE_RECIPE_MATCH_WORK};
use super::fallback_face::{LaneFit, OperandLanes};
use super::topology_cache::TopologyQueryCache;
use crate::design::extrude_travel::TravelStart;
use crate::design::extrusions::Extrusion;
use crate::design::face_resolve::{
    extrude_profile_group_operand_indices, extrude_profile_group_roots,
};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::scope_members::{OperandPlaces, ScopeGroups};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::history_records::chain::interval::StateInterval;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::states::{histories_of_scope, unique_history_state_pair};
use cadmpeg_f3d_native::history_records::{AsmHistoricalTopology, AsmHistory};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

pub(crate) struct Inputs<'a> {
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) operands: &'a mut [DesignFaceOperand],
    pub(crate) own_names: &'a mut Vec<OwnNameFace>,
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a ScopeHistories,
    pub(crate) contradicted: &'a HashSet<String>,
    pub(crate) linear_tolerance: f64,
    pub(crate) angular_tolerance: f64,
    pub(crate) state_indexes: Option<&'a super::state_index::StateIndexStore>,
}

pub(crate) fn bind(
    ctx: &DecodeContext<'_>,
    extrusions: &mut [Extrusion<'_>],
    input: &mut Inputs<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let groups = ScopeGroups::of(input.groups);
    let places = OperandPlaces::of(input.operands);
    for extrusion in extrusions {
        let ProfileRef::Planar(PlanarProfileRef::Native(native)) = &extrusion.profile else {
            continue;
        };
        let scope = extrusion.scope;
        let Some(roots) = extrude_profile_group_roots(ctx, scope, &groups)? else {
            continue;
        };
        let [root] = roots.as_slice() else {
            continue;
        };
        if root.id != *native {
            continue;
        }
        let Some(members) = extrude_profile_group_operand_indices(
            ctx,
            root,
            &groups,
            &places.list(input.operands),
        )?
        else {
            continue;
        };
        let Some((state_id, previous_state_id)) = scope
            .history_state_id()
            .zip(scope.previous_history_state_id())
        else {
            continue;
        };
        let histories = histories_of_scope(input.scope_histories.of(&scope.id), input.histories);
        let Some((history, current, previous)) =
            unique_history_state_pair(histories, state_id, previous_state_id)
        else {
            continue;
        };
        let Some(topology) = history.topology(previous) else {
            continue;
        };
        let replaces_profile = matches!(
            extrusion.travel.operation,
            DesignExtrudeOperation::Join | DesignExtrudeOperation::Cut
        ) && extrusion.travel.start == TravelStart::ProfilePlane;
        let deleted = history
            .interval(current, previous.state_id)
            .filter(|_| replaces_profile)
            .iter()
            .flat_map(StateInterval::transitions)
            .flat_map(|transition| transition.topology.faces.deleted.iter().copied())
            .collect();
        let shared_state = input
            .state_indexes
            .map(|store| store.get(history, previous));
        let named = name_faces(
            &members,
            input,
            &topology,
            &deleted,
            shared_state.as_ref(),
            losses,
        );
        let shared = take_shared_faces(&members, input, &topology, losses);
        if !named && shared.is_none() {
            continue;
        }
        let Some(faces) = member_faces(&members, input.operands) else {
            continue;
        };
        let group = root.id.clone();
        let takes_faces = format!(
            "Extrude profile group {group} takes the faces {faces:?} that the recipes of its members name:"
        );
        let Ok(selected) =
            PlanarProfileRef::historical_faces(previous_state_id, faces, vec![group.clone()])
        else {
            continue;
        };
        extrusion.profile = ProfileRef::Planar(selected);
        extrusion.inferred = true;
        if let Some(shared) = shared {
            losses.push(F3dLossCode::FeatureExtrudeProfileFaceOrderAssumed.note(format!(
                "Extrude profile group {group}: its {} members carry the same names, and the faces {shared:?} repeat them; the members without a face of their own take the faces in face-slot order.",
                members.len()
            )).about(&group));
        }
        if input.contradicted.contains(&group) {
            let disputed = F3dLossCode::FeatureExtrudeProfileFaceSetDisputed.kind();
            for loss in &mut *losses {
                if loss.code == disputed && loss.is_about(&group) {
                    // message-text: the text gets a new first part and keeps its reason
                    if let Some((_, reason)) = loss.message.split_once(": ") {
                        loss.message = format!("{takes_faces} {reason}");
                    }
                }
            }
        } else {
            for code in [
                F3dLossCode::FeatureExtrudeProfileFaceSetDisputed,
                F3dLossCode::FeatureExtrudeProfileFaceSearchCapped,
            ] {
                withdraw(losses, &code.kind(), &group);
            }
        }
    }
    Ok(())
}

fn name_faces(
    members: &[usize],
    input: &mut Inputs<'_>,
    topology: &AsmHistoricalTopology,
    deleted: &FastSet<i64>,
    shared_state: Option<&std::sync::Arc<super::state_index::StateIndex>>,
    losses: &mut Vec<LossNote>,
) -> bool {
    let mut faces = Vec::<i64>::new();
    let mut named = Vec::new();
    let mut held = FastMap::<i64, Option<()>>::default();
    let mut recipes = None;
    let mut queries = match shared_state {
        Some(shared) => TopologyQueryCache::with_state(std::sync::Arc::clone(shared)),
        None => TopologyQueryCache::default(),
    };
    for member in members {
        let Some(operand) = input.operands.get(*member) else {
            continue;
        };
        faces.extend(&operand.resolved_face_slots);
        for face in &operand.resolved_face_slots {
            insert_unique(&mut held, *face, ());
        }
        if !operand.resolved_face_slots.is_empty() || operand.resolved_active_face.is_some() {
            continue;
        }
        let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
        if !FaceRecipeIndex::reads(operand) {
            match deleted_face_with_every_name(operand, topology, deleted, &work) {
                Ok(face) => {
                    let on_plane =
                        |face: &i64| super::topology_rows::plane_of_face(topology, *face).is_some();
                    if let Some(face) = face.filter(on_plane) {
                        insert_unique(&mut held, face, ());
                        named.push((*member, face, FaceNames::FirstOperand));
                    }
                }
                Err(BudgetExhausted) => {
                    losses.push(super::deleted_named_face::work_exceeded(operand));
                }
            }
            continue;
        }
        let index = match &shared_state {
            Some(shared) => shared.face_recipes(topology),
            None => recipes.get_or_insert_with(|| FaceRecipeIndex::new(topology)),
        };
        let own = index.resolve_deleted_own_name(operand, topology, deleted, &work);
        let (face, sole, names) = match own {
            Ok(Some((face, sole))) => (face, sole, FaceNames::FirstOperand),
            Ok(None) => {
                let named = earlier_feature_face(operand, index, losses)
                    .filter(|face| deleted.is_empty() || deleted.contains(face));
                let Some(face) = named else {
                    continue;
                };
                (face, false, FaceNames::EarlierFeatures)
            }
            Err(BudgetExhausted) => {
                losses.push(super::deleted_named_face::search_exhausted(
                    &operand.id,
                    "comparing the faces that its first prefix operand names",
                ));
                continue;
            }
        };
        if super::topology_rows::plane_of_face(topology, face).is_some()
            && (sole
                || OperandLanes::of(operand, topology, &mut queries).is_some_and(|lanes| {
                    lanes.fit(&[face], topology, &mut queries) == LaneFit::Touches
                }))
        {
            insert_unique(&mut held, face, ());
            named.push((*member, face, names));
        }
    }
    named.retain(|(_, face, _)| held.get(face) == Some(&Some(())));
    faces.extend(named.iter().map(|(_, face, _)| *face));
    let tolerances = (input.linear_tolerance, input.angular_tolerance);
    if named.is_empty() || !share_plane(&faces, topology, tolerances) {
        return false;
    }
    for (index, face, names) in named {
        if let Some(operand) = input.operands.get_mut(index) {
            operand.resolved_face_slots = vec![face];
            input.own_names.push(OwnNameFace {
                operand: operand.id.clone(),
                face,
                names,
            });
        }
    }
    true
}

/// Give each unresolved member of a group one face, where all members name the
/// same faces in one plane and there is one for each of them.
fn take_shared_faces(
    members: &[usize],
    input: &mut Inputs<'_>,
    topology: &AsmHistoricalTopology,
    losses: &mut Vec<LossNote>,
) -> Option<BTreeSet<i64>> {
    let mut shared = None::<BTreeSet<i64>>;
    let mut held = BTreeSet::new();
    let mut open = Vec::new();
    for index in members {
        let operand = input.operands.get(*index)?;
        let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
        let named = match faces_with_full_name(operand, topology, &work) {
            Ok(named) => named,
            Err(BudgetExhausted) => {
                losses.push(super::deleted_named_face::work_exceeded(operand));
                return None;
            }
        };
        if named.len() != members.len() || shared.as_ref().is_some_and(|faces| *faces != named) {
            return None;
        }
        match operand.resolved_face_slots[..] {
            [] if operand.resolved_active_face.is_none() => open.push(*index),
            [face] if named.contains(&face) && held.insert(face) => {}
            _ => return None,
        }
        shared = Some(named);
    }
    let shared = shared.filter(|_| members.len() > 1 && !open.is_empty())?;
    let faces = shared.iter().copied().collect::<Vec<_>>();
    if !share_plane(
        &faces,
        topology,
        (input.linear_tolerance, input.angular_tolerance),
    ) {
        return None;
    }
    for (index, face) in open.into_iter().zip(shared.difference(&held)) {
        input.operands[index].resolved_face_slots = vec![*face];
    }
    Some(shared)
}

fn member_faces(members: &[usize], operands: &[DesignFaceOperand]) -> Option<Vec<i64>> {
    let mut seen = FastSet::default();
    members
        .iter()
        .map(|index| {
            let [face] = operands.get(*index)?.resolved_face_slots.as_slice() else {
                return None;
            };
            seen.insert(*face).then_some(*face)
        })
        .collect()
}

#[cfg(test)]
mod tests;
