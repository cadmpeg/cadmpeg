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
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

/// Take the face from each profile member whose selection uses cached geometry.
/// The profile of its Extrude becomes native, the group leaves `places`, and the
/// losses about the withdrawn faces go.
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
    for group in groups.iter().filter(|group| selects_profile(group)) {
        let mut withdrawn = Vec::new();
        let mut others_hold_faces = false;
        for operand in operands
            .iter_mut()
            .filter(|operand| in_group(operand, group))
        {
            if native_stream(&operand.id)
                .is_some_and(|stream| lost.uses_cache(stream, operand.record_index()))
            {
                clear(operand);
                withdrawn.push(format!("Face operand {}", operand.id));
            } else if !operand.resolved_face_slots.is_empty() {
                others_hold_faces = true;
            }
        }
        if withdrawn.is_empty() {
            continue;
        }
        if !others_hold_faces {
            withdrawn.push(format!("Extrude profile group {}", group.id));
        }
        losses.retain(|loss| !withdrawn.iter().any(|name| names(&loss.message, name)));
        places.remove(&group.id);
        for extrusion in extrusions.iter_mut().filter(|extrusion| {
            extrusion.scope.record_index == group.scope_record_index
                && native_stream(&extrusion.scope.id) == native_stream(&group.id)
        }) {
            let native = match &extrusion.profile {
                ProfileRef::Planar(PlanarProfileRef::HistoricalFaces { native, .. }) => {
                    match native.as_slice() {
                        [root] => root.clone(),
                        _ => extrusion.scope.id.clone(),
                    }
                }
                ProfileRef::Planar(PlanarProfileRef::Faces(_)) => group.id.clone(),
                _ => continue,
            };
            extrusion.profile = ProfileRef::Planar(PlanarProfileRef::Native(native));
            extrusion.inferred = false;
        }
    }
}

#[cfg(test)]
mod tests;
