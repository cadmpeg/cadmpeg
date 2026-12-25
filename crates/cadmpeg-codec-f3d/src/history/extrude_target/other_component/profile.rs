// SPDX-License-Identifier: Apache-2.0
//! Bind the Extrude profiles whose members select faces of a body in another
//! component ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).

use std::collections::HashMap;

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use super::{selects_for, Inputs, LimitFaces};
use crate::design::decode::operands::limit_places::LimitPlaces;
use crate::design::extrusions::Extrusion;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::history::brep_source::historical_brep_source;
use crate::history::extrude_target::{share_plane, sole};
use crate::history::face_operand_history::bind_historical_recipe_reference_candidates;
use crate::history::face_recipe::own_name::named_faces;
use crate::history::face_recipe::{FaceRecipeIndex, MAX_FACE_RECIPE_MATCH_WORK};
use crate::history::recipe_index::RecipeTopologyCache;
use crate::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistory};
use crate::records::feature::extrude::limit_face::DesignExtrudeLimitFace;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayloadMut};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::face::DesignFaceOperand;

/// The faces of each native profile group in `places`, one for each member and
/// in member order. A group has none where one of its members gives no face.
/// The losses that keep such a group native for the faces of the history of the
/// Extrude go.
pub(crate) fn bind(
    extrusions: &[Extrusion<'_>],
    operands: &[DesignFaceOperand],
    places: &HashMap<String, LimitPlaces>,
    inputs: &Inputs<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<LimitFaces, CodecError> {
    let mut found = Vec::new();
    if places.is_empty() {
        return Ok(found);
    }
    let ordinals = crate::design::features::ordinals(inputs.scopes, inputs.timelines);
    for extrusion in extrusions {
        let ProfileRef::Planar(PlanarProfileRef::Native(native)) = &extrusion.profile else {
            continue;
        };
        let (Some(places), Some(group)) = (
            places.get(native),
            sole(inputs.groups.iter().filter(|group| group.id == *native)),
        ) else {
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
        let (Some(members), Some(entered)) =
            (members, inputs.entered(extrusion.scope, places, &ordinals))
        else {
            continue;
        };
        let Some(faces) = inputs.profile_faces(entered, (group, places), &members)? else {
            continue;
        };
        let stays_native = format!("Extrude profile group {native} stays native:");
        losses.retain(|loss| !loss.message.contains(&stays_native));
        found.extend(
            faces
                .into_iter()
                .map(|face| (extrusion.scope.id.clone(), face)),
        );
    }
    Ok(found)
}

pub(crate) fn state(scopes: &mut [DesignParameterScope], faces: LimitFaces) {
    for (id, face) in faces {
        let Some(scope) = scopes.iter_mut().find(|scope| scope.id == id) else {
            continue;
        };
        if let DesignScopePayloadMut::Extrude(Some(extrude)) = scope.payload_mut() {
            extrude.extrude_profile_faces.push(face);
        }
    }
}

impl Inputs<'_> {
    fn profile_faces(
        &self,
        (history, state): (&AsmHistory, &AsmDeltaState),
        (group, places): (&DesignConstructionOperandGroup, &LimitPlaces),
        members: &[&DesignFaceOperand],
    ) -> Result<Option<Vec<DesignExtrudeLimitFace>>, CodecError> {
        let Some((brep_source, topology)) =
            historical_brep_source(&history.id).zip(history.topology(state))
        else {
            return Ok(None);
        };
        let Some(slots) = named_slots(members, &topology)? else {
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
) -> Result<Option<Vec<i64>>, CodecError> {
    let index = FaceRecipeIndex::new(topology);
    let mut recipes = RecipeTopologyCache::default();
    let mut slots = Vec::new();
    for member in members {
        let mut operand = DesignFaceOperand::clone(member);
        for reference in &mut operand.recipe_references {
            bind_historical_recipe_reference_candidates(reference, topology, &mut recipes)?;
        }
        let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
        let slot = sole(named_faces(&operand, topology).into_iter()).or_else(|| {
            index
                .resolve_own_name(&operand, topology, &work)
                .ok()
                .flatten()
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
