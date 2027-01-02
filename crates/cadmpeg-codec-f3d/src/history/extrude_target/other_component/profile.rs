// SPDX-License-Identifier: Apache-2.0
//! Bind the Extrude profiles whose members select faces of a body in another
//! component ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use super::{clear, selects_for, Inputs, LimitFaces};
use crate::design::decode::operands::limit_places::{selects_profile, LimitPlaces};
use crate::design::extrusions::Extrusion;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::history::brep_source::historical_brep_source;
use crate::history::extrude_target::{share_plane, sole};
use crate::history::face_operand_history::bind_historical_recipe_reference_candidates;
use crate::history::face_recipe::own_name::{face_before_change, named_faces};
use crate::history::face_recipe::{FaceRecipeIndex, MAX_FACE_RECIPE_MATCH_WORK};
use crate::history::recipe_index::RecipeTopologyCache;
use cadmpeg_f3d_native::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistory};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignExtrudeLimitFace;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

/// The faces of each profile group in `places`, one for each member and in
/// member order. A group has none where one of its members gives no face. The
/// faces of the history of the Extrude that such a group holds, and the losses
/// about them, go.
pub(crate) fn bind(
    extrusions: &mut [Extrusion<'_>],
    operands: &mut [DesignFaceOperand],
    places: &HashMap<String, LimitPlaces>,
    inputs: &Inputs<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<LimitFaces, CodecError> {
    let mut found = Vec::new();
    if places.is_empty() {
        return Ok(found);
    }
    let ordinals = crate::design::features::ordinals(inputs.scopes, inputs.order);
    for extrusion in extrusions {
        let scope = extrusion.scope;
        let Some((group, places)) = placed_group(extrusion, places, inputs.groups) else {
            continue;
        };
        let members = group
            .members()
            .iter()
            .map(|member| {
                sole(operands.iter().filter(|operand| {
                    selects_for(operand, group) && operand.record_index() == member.value
                }))
            })
            .collect::<Option<Vec<_>>>();
        let (Some(members), Some(entered)) = (members, inputs.entered(scope, places, &ordinals))
        else {
            continue;
        };
        let Some(faces) = inputs.profile_faces(entered, (group, places), &members, losses)? else {
            continue;
        };
        let mut withdrawn = HashSet::from([group.id.clone()]);
        for operand in operands
            .iter_mut()
            .filter(|operand| selects_for(operand, group))
        {
            clear(operand);
            withdrawn.insert(operand.id.clone());
        }
        losses.retain(|loss| !loss.subjects().any(|subject| withdrawn.contains(subject)));
        extrusion.profile = ProfileRef::Planar(PlanarProfileRef::Native(group.id.clone()));
        extrusion.inferred = false;
        found.extend(faces.into_iter().map(|face| (scope.id.clone(), face)));
    }
    Ok(found)
}

/// The sole profile group of `extrusion`, where it is in `places` and the profile
/// is native or holds faces.
fn placed_group<'g, 'p>(
    extrusion: &Extrusion<'_>,
    places: &'p HashMap<String, LimitPlaces>,
    groups: &'g [DesignConstructionOperandGroup],
) -> Option<(&'g DesignConstructionOperandGroup, &'p LimitPlaces)> {
    if !matches!(
        extrusion.profile,
        ProfileRef::Planar(
            PlanarProfileRef::Native(_)
                | PlanarProfileRef::HistoricalFaces { .. }
                | PlanarProfileRef::Faces(_)
        )
    ) {
        return None;
    }
    let scope = extrusion.scope;
    let group = sole(groups.iter().filter(|group| {
        group.scope_record_index == scope.record_index
            && native_stream(&group.id) == native_stream(&scope.id)
            && selects_profile(group)
    }))?;
    Some((group, places.get(&group.id)?))
}

pub(crate) fn state(scopes: &mut [DesignParameterScope], faces: LimitFaces) {
    crate::history::extrude_target::apply_extrude_state(scopes, faces, |extrude, face| {
        extrude.extrude_profile_faces.push(face);
    });
}

impl Inputs<'_> {
    fn profile_faces(
        &self,
        (history, state): (&AsmHistory, &AsmDeltaState),
        (group, places): (&DesignConstructionOperandGroup, &LimitPlaces),
        members: &[&DesignFaceOperand],
        losses: &mut Vec<LossNote>,
    ) -> Result<Option<Vec<DesignExtrudeLimitFace>>, CodecError> {
        let Some((brep_source, topology)) =
            historical_brep_source(&history.id).zip(history.topology(state))
        else {
            return Ok(None);
        };
        let shared_state = self.state_indexes.map(|store| store.get(history, state));
        let Some(slots) = named_slots(members, &topology, shared_state.as_ref(), losses)? else {
            return Ok(None);
        };
        let tolerances = (self.linear_tolerance, self.angular_tolerance);
        if !share_plane(&slots, &topology, tolerances) {
            return Ok(None);
        }
        Ok(members
            .iter()
            .zip(slots)
            .map(|(operand, slot)| {
                let sample = topology
                    .face_samples
                    .iter()
                    .find(|sample| sample.face == slot)?;
                Some(DesignExtrudeLimitFace {
                    group_record_index: group.record_index,
                    record_index: operand.record_index(),
                    own: places.own.place.clone(),
                    target: places.target.place.clone(),
                    brep_source: brep_source.to_owned(),
                    state_id: state.state_id,
                    face: crate::history::input_states::face(sample),
                    by_own_name: true,
                })
            })
            .collect())
    }
}

/// The face of `topology` that the names of each of `members` give, where they
/// give each member another one.
fn named_slots(
    members: &[&DesignFaceOperand],
    topology: &AsmHistoricalTopology,
    shared_state: Option<&std::sync::Arc<crate::history::state_index::StateIndex>>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<Vec<i64>>, CodecError> {
    let owned_index = shared_state
        .is_none()
        .then(|| FaceRecipeIndex::new(topology));
    let index = match (
        shared_state.map(std::sync::Arc::as_ref),
        owned_index.as_ref(),
    ) {
        (Some(shared), _) => shared.face_recipes(topology),
        (None, Some(index)) => index,
        (None, None) => return Ok(None),
    };
    let mut recipes = match shared_state {
        Some(shared) => RecipeTopologyCache::with_state(std::sync::Arc::clone(shared)),
        None => RecipeTopologyCache::default(),
    };
    let mut slots = Vec::new();
    for member in members {
        let mut operand = DesignFaceOperand::clone(member);
        for reference in &mut operand.recipe_references {
            bind_historical_recipe_reference_candidates(reference, topology, &mut recipes)?;
        }
        let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
        let slot = sole(named_faces(&operand, topology).into_iter()).or_else(|| {
            let named = match index.resolve_own_name(&operand, topology, &work) {
                Ok(None) => face_before_change(&operand, topology, &work),
                named => named,
            };
            match named {
                Ok(slot) => slot,
                Err(cadmpeg_core::decode::BudgetExhausted) => {
                    losses.push(crate::history::deleted_named_face::work_exceeded(&operand));
                    None
                }
            }
        });
        let Some(slot) = slot.filter(|slot| !slots.contains(slot)) else {
            return Ok(None);
        };
        slots.push(slot);
    }
    Ok(Some(slots))
}

#[cfg(test)]
mod tests;
