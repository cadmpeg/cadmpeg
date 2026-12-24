// SPDX-License-Identifier: Apache-2.0
//! Select the faces of an Extrude profile by the names that the recipes of its
//! members store for them.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use super::face_operand_history::OwnNameFace;
use super::face_recipe::{FaceRecipeIndex, MAX_FACE_RECIPE_MATCH_WORK};
use super::fallback_face::{LaneFit, OperandLanes};
use super::topology_cache::TopologyQueryCache;
use crate::design::extrusions::Extrusion;
use crate::design::face_resolve::{
    extrude_profile_group_operand_indices, extrude_profile_group_roots,
};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::history_records::states::{histories_of_scope, unique_history_state_pair};
use crate::history_records::{AsmHistoricalTopology, AsmHistory};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::face::DesignFaceOperand;

pub(crate) struct Inputs<'a> {
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) operands: &'a mut [DesignFaceOperand],
    /// The faces that the recipes of operands name, not charged yet.
    pub(crate) own_names: &'a mut Vec<OwnNameFace>,
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a HashMap<String, String>,
}

/// Give each member without a face, of an Extrude profile group that every
/// other rule leaves native, the planar face that the first prefix operand of
/// its recipe names. A group whose members then each have a face of their own
/// is the profile, and `losses` drops the notes that keep it native.
pub(crate) fn bind(
    ctx: &DecodeContext<'_>,
    extrusions: &mut [Extrusion<'_>],
    input: &mut Inputs<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    for extrusion in extrusions {
        let ProfileRef::Planar(PlanarProfileRef::Native(native)) = &extrusion.profile else {
            continue;
        };
        let scope = extrusion.scope;
        let Some(roots) = extrude_profile_group_roots(ctx, scope, input.groups)? else {
            continue;
        };
        let [root] = roots.as_slice() else {
            continue;
        };
        if root.id != *native {
            continue;
        }
        let Some(members) =
            extrude_profile_group_operand_indices(ctx, root, input.groups, input.operands)?
        else {
            continue;
        };
        let Some((state_id, previous_state_id)) = scope
            .history_state_id()
            .zip(scope.previous_history_state_id())
        else {
            continue;
        };
        let histories = histories_of_scope(&scope.id, input.scope_histories, input.histories);
        let Some(topology) = unique_history_state_pair(histories, state_id, previous_state_id)
            .and_then(|(history, _, previous)| history.topology(previous))
        else {
            continue;
        };
        name_faces(&members, input, &topology);
        let Some(faces) = member_faces(&members, input.operands) else {
            continue;
        };
        let group = root.id.clone();
        let Ok(selected) =
            PlanarProfileRef::historical_faces(previous_state_id, faces, vec![group.clone()])
        else {
            continue;
        };
        extrusion.profile = ProfileRef::Planar(selected);
        extrusion.inferred = true;
        let stays_native = format!("Extrude profile group {group} stays native:");
        losses.retain(|loss| !loss.message.starts_with(&stays_native));
    }
    Ok(())
}

/// Select the named face of each of `members` that has none. A face that
/// another member has or names selects nothing.
fn name_faces(members: &[usize], input: &mut Inputs<'_>, topology: &AsmHistoricalTopology) {
    let mut named = Vec::new();
    let mut held = HashMap::<i64, usize>::new();
    let mut recipes = None;
    let mut queries = TopologyQueryCache::default();
    for index in members {
        let Some(operand) = input.operands.get(*index) else {
            continue;
        };
        for face in &operand.resolved_face_slots {
            *held.entry(*face).or_default() += 1;
        }
        if !operand.resolved_face_slots.is_empty()
            || operand.resolved_active_face.is_some()
            || !FaceRecipeIndex::reads(operand)
        {
            continue;
        }
        let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
        let own = recipes
            .get_or_insert_with(|| FaceRecipeIndex::new(topology))
            .resolve_own_name(operand, topology, &work);
        let Ok(Some(face)) = own else {
            continue;
        };
        // A profile face is planar and borders the faces of each prefix operand.
        if super::selection::unique_face_plane(topology, face).is_some()
            && OperandLanes::of(operand, topology, &mut queries)
                .is_some_and(|lanes| lanes.fit(&[face], topology, &mut queries) == LaneFit::Touches)
        {
            *held.entry(face).or_default() += 1;
            named.push((*index, face));
        }
    }
    for (index, face) in named {
        if held.get(&face) != Some(&1) {
            continue;
        }
        if let Some(operand) = input.operands.get_mut(index) {
            operand.resolved_face_slots = vec![face];
            input.own_names.push(OwnNameFace {
                operand: operand.id.clone(),
                face,
            });
        }
    }
}

/// The one face of each of `members`, where no two have the same one.
fn member_faces(members: &[usize], operands: &[DesignFaceOperand]) -> Option<Vec<i64>> {
    let mut seen = HashSet::new();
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
