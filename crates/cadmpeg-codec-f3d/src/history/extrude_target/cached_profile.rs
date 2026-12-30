// SPDX-License-Identifier: Apache-2.0
//! Withdraw the profile faces of Extrudes that use the geometry that the design
//! cached for a lost face ([spec §9](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d/09-face-edits-and-sheet-metal.md)).

use std::collections::HashMap;

use cadmpeg_ir::report::loss::LossNote;

use super::in_group;
use super::other_component::{clear, profile::names};
use crate::design::decode::operands::limit_places::{selects_profile, LimitPlaces};
use crate::design::decode::operands::lost_references::LostReferences;
use crate::design::extrusions::Extrusion;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

/// Take the face from each profile member whose selection uses cached geometry.
/// The profile of its Extrude becomes native, and the losses about the withdrawn
/// faces go. A profile that the end caps or the deleted faces of the transition
/// give stays, where its cached members hold no face of their own. The group of
/// each cached member leaves `places`.
pub(crate) fn withdraw(
    extrusions: &mut [Extrusion<'_>],
    operands: &mut [DesignFaceOperand],
    groups: &[DesignConstructionOperandGroup],
    lost: &LostReferences,
    places: &mut HashMap<String, LimitPlaces>,
    losses: &mut Vec<LossNote>,
) {
    if lost.is_empty() {
        return;
    }
    let is_cached = |operand: &DesignFaceOperand| {
        native_stream(&operand.id)
            .is_some_and(|stream| lost.uses_cache(stream, operand.record_index()))
    };
    let holds_face = |operand: &DesignFaceOperand| {
        !operand.resolved_face_slots.is_empty() || operand.resolved_active_face.is_some()
    };
    for group in groups.iter().filter(|group| selects_profile(group)) {
        let mut withdrawn = Vec::new();
        for operand in operands
            .iter_mut()
            .filter(|operand| in_group(operand, group) && is_cached(operand))
        {
            places.remove(&group.id);
            if holds_face(operand) {
                clear(operand);
                withdrawn.push(format!("Face operand {}", operand.id));
            }
        }
        if withdrawn.is_empty() {
            continue;
        }
        let mut roots = Vec::new();
        for extrusion in extrusions.iter_mut().filter(|extrusion| {
            extrusion.scope.record_index == group.scope_record_index
                && native_stream(&extrusion.scope.id) == native_stream(&group.id)
        }) {
            let held = match &extrusion.profile {
                ProfileRef::Planar(PlanarProfileRef::HistoricalFaces { native, .. }) => {
                    native.as_slice().to_vec()
                }
                ProfileRef::Planar(PlanarProfileRef::Faces(_)) => vec![group.id.clone()],
                _ => continue,
            };
            let native = match held.as_slice() {
                [root] => root.clone(),
                _ => extrusion.scope.id.clone(),
            };
            extrusion.profile = ProfileRef::Planar(PlanarProfileRef::Native(native));
            extrusion.inferred = false;
            roots.extend(
                held.iter()
                    .map(|root| format!("Extrude profile group {root}")),
            );
        }
        let others_hold_faces = groups
            .iter()
            .filter(|other| {
                selects_profile(other)
                    && other.scope_record_index == group.scope_record_index
                    && native_stream(&other.id) == native_stream(&group.id)
            })
            .any(|other| {
                operands.iter().any(|operand| {
                    in_group(operand, other) && !is_cached(operand) && holds_face(operand)
                })
            });
        let order = F3dLossCode::FeatureExtrudeProfileFaceOrderAssumed.kind();
        losses.retain(|loss| {
            let about = |records: &[String]| records.iter().any(|name| names(&loss.message, name));
            let stays = others_hold_faces && loss.code == order;
            !about(&withdrawn) && (stays || !about(&roots))
        });
    }
}

#[cfg(test)]
mod tests;
