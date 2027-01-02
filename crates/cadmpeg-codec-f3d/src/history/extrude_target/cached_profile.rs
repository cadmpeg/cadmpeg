// SPDX-License-Identifier: Apache-2.0
//! Withdraw the faces that Extrude profiles take from their own history by the
//! recipe of a lost face whose geometry the design cached ([spec §9](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d/09-face-edits-and-sheet-metal.md)).

use std::collections::HashSet;

use cadmpeg_ir::report::loss::LossNote;

use super::other_component::clear;
use crate::design::decode::operands::limit_places::selects_profile;
use crate::design::decode::operands::lost_references::LostReferences;
use crate::design::extrusions::Extrusion;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::scope_members::in_group;
use crate::history::face_operand_history::UnnamedFaces;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

/// What gives the faces of the profile members.
pub(crate) struct FaceSources<'a> {
    pub(crate) lost: &'a LostReferences,
    pub(crate) unnamed: &'a UnnamedFaces,
}

impl FaceSources<'_> {
    /// Whether the names of a recipe with cached geometry give the face of
    /// `operand`.
    fn names_cached(&self, operand: &DesignFaceOperand) -> bool {
        native_stream(&operand.id)
            .is_some_and(|stream| self.lost.uses_cache(stream, operand.record_index()))
            && self
                .unnamed
                .get(&operand.id)
                .is_none_or(|face| operand.resolved_face_slots != [*face])
    }
}

/// Take the face from each profile member whose selection uses cached geometry
/// and whose recipe names give its face. The profile of its Extrude becomes
/// native, and the losses about the withdrawn faces go. A face that the pick tag
/// gives or that the transition deletes stays, and so does a profile whose cached
/// members hold no other face. A face that the operation keeps is larger than the
/// lost one. A face of another component binds after this pass.
pub(crate) fn withdraw(
    extrusions: &mut [Extrusion<'_>],
    operands: &mut [DesignFaceOperand],
    groups: &[DesignConstructionOperandGroup],
    sources: &FaceSources<'_>,
    losses: &mut Vec<LossNote>,
) {
    if sources.lost.is_empty() {
        return;
    }
    let holds_face = |operand: &DesignFaceOperand| {
        !operand.resolved_face_slots.is_empty() || operand.resolved_active_face.is_some()
    };
    for group in groups.iter().filter(|group| selects_profile(group)) {
        let mut withdrawn = HashSet::new();
        for operand in operands
            .iter_mut()
            .filter(|operand| in_group(&**operand, group) && sources.names_cached(operand))
        {
            if holds_face(operand) {
                clear(operand);
                withdrawn.insert(operand.id.clone());
            }
        }
        if withdrawn.is_empty() {
            continue;
        }
        let mut roots = HashSet::new();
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
            roots.extend(held);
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
                    in_group(operand, other)
                        && !sources.names_cached(operand)
                        && holds_face(operand)
                })
            });
        let order = F3dLossCode::FeatureExtrudeProfileFaceOrderAssumed.kind();
        losses.retain(|loss| {
            let order_stays = others_hold_faces && loss.code == order;
            !loss.subjects().any(|subject| {
                withdrawn.contains(subject) || (!order_stays && roots.contains(subject))
            })
        });
    }
}

#[cfg(test)]
mod tests;
