// SPDX-License-Identifier: Apache-2.0
//! Find the one-sided Extrudes whose termination group selects no face that the
//! design holds, and take their end from the end face that they make or from the
//! face that they move.

use cadmpeg_core::CodecError;

use super::absent_sketch::CapProfile;
use super::other_component::LimitFaces;
use super::{in_group, sole, Targets};
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::extrusions::Extrusion;
use crate::design::face_resolve::{selected_limit, FaceSelection};
use crate::design::profile_select::cap_regions::end_face;
use crate::design::profile_select::ExtrudeProfileResolution;
use crate::design::scope_members::Operands;
use crate::design::sketches::Sketch;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignExtrudeShownEnd;
use cadmpeg_f3d_native::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudeStart};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeFaceRole;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

/// The face-extend option that ends an Extrude at the selected face alone,
/// extended past its bounds.
const SELECTED_FACE: u32 = 1;

pub(crate) struct Inputs<'a> {
    pub(crate) sketches: &'a [Sketch],
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) operands: &'a Operands<'a, DesignFaceOperand>,
    pub(crate) targets: &'a Targets,
    /// The faces in other occurrences that limit an Extrude.
    pub(crate) limit_faces: &'a LimitFaces,
    pub(crate) resolution: ExtrudeProfileResolution<'a>,
}

pub(crate) type ShownEnds = Vec<(String, DesignExtrudeShownEnd)>;

pub(crate) fn read(
    extrusions: &[Extrusion<'_>],
    inputs: &Inputs<'_>,
) -> Result<ShownEnds, CodecError> {
    let mut found = Vec::new();
    for extrusion in extrusions {
        let Some((group_record_index, record_index)) = inputs.lost_target(extrusion)? else {
            continue;
        };
        let sketch = extrusion
            .profile
            .planar()
            .and_then(|planar| planar.sketch())
            .and_then(|id| inputs.sketches.iter().find(|sketch| sketch.id == *id));
        let Some(sketch) = sketch else {
            continue;
        };
        if let Some(height) = end_face::height(extrusion, sketch, &inputs.resolution)? {
            let end = DesignExtrudeShownEnd {
                group_record_index,
                record_index,
                height,
            };
            found.push((extrusion.scope.id.clone(), end));
        }
    }
    Ok(found)
}

/// The ends of the Extrudes whose profile is a face that they move. The made
/// face shows the target.
pub(crate) fn of_moved_faces(
    extrusions: &[Extrusion<'_>],
    profiles: &[CapProfile],
    inputs: &Inputs<'_>,
) -> Result<ShownEnds, CodecError> {
    let mut found = Vec::new();
    for profile in profiles {
        let Some(height) = profile.moved_end() else {
            continue;
        };
        let Some(extrusion) = extrusions
            .iter()
            .find(|extrusion| profile.is_of(extrusion.scope))
        else {
            continue;
        };
        if let Some((group_record_index, record_index)) = inputs.lost_target(extrusion)? {
            let end = DesignExtrudeShownEnd {
                group_record_index,
                record_index,
                height,
            };
            found.push((extrusion.scope.id.clone(), end));
        }
    }
    Ok(found)
}

pub(crate) fn state(scopes: &mut [DesignParameterScope], ends: ShownEnds) {
    super::apply_extrude_state(scopes, ends, |extrude, end| {
        extrude.extrude_shown_end = Some(end);
    });
}

impl Inputs<'_> {
    /// The termination group and its member, where the member is a face operand
    /// without a face, and the end has no offset from the target.
    fn lost_target(&self, extrusion: &Extrusion<'_>) -> Result<Option<(u32, u32)>, CodecError> {
        let scope = extrusion.scope;
        let admits = scope.extrude_prologue().is_some_and(|prologue| {
            prologue.extent() == Some(DesignExtrudeExtent::OneSidedToFace)
                && prologue.start() == DesignExtrudeStart::ProfilePlane
                && prologue.solid_operation()
                && prologue
                    .direction_face_extend_values()
                    .is_some_and(|[_, extend]| extend == SELECTED_FACE)
        });
        let TravelSides::One(TravelEnd::Faces {
            group: id,
            offset: Some(offset),
        }) = &extrusion.travel.sides
        else {
            return Ok(None);
        };
        let selects_a_face = || {
            self.targets
                .get(&scope.id)
                .is_some_and(|target| target.face.is_some())
        };
        if !admits || *offset != 0.0 || extrusion.profile_places.is_some() || selects_a_face() {
            return Ok(None);
        }
        let group = sole(self.groups.iter().filter(|group| group.id == *id))
            .filter(|group| group.extrude_face_role() == Some(DesignExtrudeFaceRole::Termination));
        let Some(group) = group else {
            return Ok(None);
        };
        let is_bound = self.limit_faces.iter().any(|(extrude, face)| {
            *extrude == scope.id && face.group_record_index == group.record_index
        });
        if is_bound {
            return Ok(None);
        }
        let [member] = group.members() else {
            return Ok(None);
        };
        let operand = sole(
            self.operands
                .iter()
                .filter(|operand| in_group(operand, group))
                .filter(|operand| operand.record_index() == member.value),
        );
        let is_bare = operand.is_some_and(names_no_face);
        let is_native = matches!(
            selected_limit(scope, group, self.operands)?,
            FaceSelection::Native(_)
        );
        Ok((is_bare && is_native).then_some((group.record_index, member.value)))
    }
}

/// Whether the recipe of `operand` gives no face, and no candidate for it.
fn names_no_face(operand: &DesignFaceOperand) -> bool {
    operand.resolved_face_slots.is_empty()
        && operand.resolved_active_face.is_none()
        && operand.candidate_faces.is_empty()
        && operand.preceding_candidate_faces.is_empty()
        && operand.changed_candidate_faces.is_empty()
        && operand.historical_support_contexts.is_empty()
        && operand.recipe_face_bindings.iter().all(Vec::is_empty)
}

#[cfg(test)]
mod tests;
