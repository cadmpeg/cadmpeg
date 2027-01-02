// SPDX-License-Identifier: Apache-2.0
//! Find the one-sided Extrudes whose termination group selects no face that the
//! design holds, and take their end from the end face that they make or from the
//! face that they move. Where that face shows no end, keep what names the target
//! in another occurrence.

use std::collections::HashMap;

use cadmpeg_core::CodecError;

use super::absent_sketch::CapProfile;
use super::other_component::LimitFaces;
use super::{in_group, sole, Targets};
use crate::design::decode::operands::limit_places::LimitPlaces;
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::extrusions::Extrusion;
use crate::design::face_resolve::{selected_limit, FaceSelection};
use crate::design::profile_select::cap_regions::end_face;
use crate::design::profile_select::ExtrudeProfileResolution;
use crate::design::scope_members::Operands;
use crate::design::sketches::Sketch;
use crate::history::face_recipe::own_name::stored_own_names;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::{
    DesignExtrudeOutsideTarget, DesignExtrudeShownEnd,
};
use cadmpeg_f3d_native::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudeStart};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeFaceRole;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteReal};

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
    /// The places of the groups that select in another occurrence.
    pub(crate) places: &'a HashMap<String, LimitPlaces>,
    pub(crate) resolution: ExtrudeProfileResolution<'a>,
}

#[derive(Default)]
pub(crate) struct ShownEnds {
    ends: Vec<(String, DesignExtrudeShownEnd)>,
    outside: Vec<(String, DesignExtrudeOutsideTarget)>,
}

impl ShownEnds {
    pub(crate) fn extend(&mut self, other: Self) {
        self.ends.extend(other.ends);
        self.outside.extend(other.outside);
    }
}

/// A termination group and its member, which selects no face.
struct Lost<'a> {
    group: &'a DesignConstructionOperandGroup,
    operand: &'a DesignFaceOperand,
}

impl Lost<'_> {
    fn shown_at(&self, height: FiniteReal) -> DesignExtrudeShownEnd {
        DesignExtrudeShownEnd {
            group_record_index: self.group.record_index,
            record_index: self.operand.record_index(),
            height,
        }
    }
}

pub(crate) fn read(
    extrusions: &[Extrusion<'_>],
    inputs: &Inputs<'_>,
) -> Result<ShownEnds, CodecError> {
    let mut found = ShownEnds::default();
    for extrusion in extrusions {
        let Some(lost) = inputs.lost_target(extrusion)? else {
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
            let end = lost.shown_at(height);
            found.ends.push((extrusion.scope.id.clone(), end));
        } else if let Some(target) = inputs.outside(&lost, extrusion, sketch) {
            found.outside.push((extrusion.scope.id.clone(), target));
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
    let mut found = ShownEnds::default();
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
        if let Some(lost) = inputs.lost_target(extrusion)? {
            let end = lost.shown_at(height);
            found.ends.push((extrusion.scope.id.clone(), end));
        }
    }
    Ok(found)
}

pub(crate) fn state(scopes: &mut [DesignParameterScope], shown: ShownEnds) {
    super::apply_extrude_state(scopes, shown.ends, |extrude, end| {
        extrude.extrude_shown_end = Some(end);
    });
    super::apply_extrude_state(scopes, shown.outside, |extrude, target| {
        extrude.extrude_outside_targets.push(target);
    });
}

impl<'a> Inputs<'a> {
    /// The names of a lost target in an occurrence that the root component
    /// holds, and the plane in which the stored step ends. The Extrude works in
    /// the root component, whose frame the stored states have.
    fn outside(
        &self,
        lost: &Lost<'_>,
        extrusion: &Extrusion<'_>,
        sketch: &Sketch,
    ) -> Option<DesignExtrudeOutsideTarget> {
        let places = self.places.get(&lost.group.id)?;
        let (own, target) = (&places.own.place, &places.target.place);
        if places.elsewhere() || !own.keys.is_empty() || target.keys.len() != 1 {
            return None;
        }
        let names = stored_own_names(lost.operand)?;
        let (origin, end_normal) = end_face::plane(extrusion, sketch, &self.resolution)?;
        Some(DesignExtrudeOutsideTarget {
            group_record_index: lost.group.record_index,
            record_index: lost.operand.record_index(),
            own: own.clone(),
            target: target.clone(),
            names,
            end_origin: FinitePoint3::new(origin)?,
            end_normal,
        })
    }

    /// The termination group and its member, where the member is a face operand
    /// without a face, and the end has no offset from the target.
    fn lost_target(&self, extrusion: &Extrusion<'_>) -> Result<Option<Lost<'a>>, CodecError> {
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
        let Some(operand) = operand.filter(|operand| names_no_face(operand)) else {
            return Ok(None);
        };
        let is_native = matches!(
            selected_limit(scope, group, self.operands)?,
            FaceSelection::Native(_)
        );
        Ok(is_native.then_some(Lost { group, operand }))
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
