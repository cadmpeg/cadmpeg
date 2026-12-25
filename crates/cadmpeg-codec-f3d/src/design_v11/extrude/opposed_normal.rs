// SPDX-License-Identifier: Apache-2.0
//! The direction of an extrusion whose stored profile normal points against
//! its sketch.

use cadmpeg_ir::report::loss::LossNote;

use crate::design_v11::body::Source;
use crate::loss::F3dLossCode;
use crate::records::feature::extrude::opposed_normal::DesignExtrudeCapSide;
use crate::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudePrologue};
use crate::records::feature::scope::DesignExtrudeScope;

/// The direction that the stored caps give in place of `reversed`, the
/// direction along the present sketch normal. The caps and the stored normal
/// decide nothing where the sketch is not known to have their frame, the
/// component of the extrusion. `offset_start` states that the extrusion starts at
/// an offset from the profile plane.
pub(super) fn direction(
    stored: &DesignExtrudeScope,
    reversed: Option<bool>,
    offset_start: bool,
    source: &Source<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<bool> {
    let stated = reversed?;
    let Some(opposed) = stored.extrude_opposed_normal else {
        return Some(stated);
    };
    let caps = opposed
        .caps
        .filter(|_| source.read.profile_in_own_component(source.scope));
    match caps {
        Some(DesignExtrudeCapSide::WithSketch) => Some(stated),
        Some(DesignExtrudeCapSide::AgainstSketch) => {
            losses.push(F3dLossCode::FeatureExtrudeDirectionByCapsAssumed.note(format!(
                "Extrude {} runs to the side of its sketch on which its stored caps lie. The profile normal of its scope is opposite to the sketch normal, and its distance along the sketch normal gives the other side (DR-4697).",
                source.feature
            )));
            Some(!stated)
        }
        None => {
            let charged = stored
                .extrude_prologue
                .is_some_and(|prologue| depends_on_normal(prologue, offset_start));
            if charged {
                let reason = if opposed.caps.is_some() {
                    "the stored caps are not used, because the sketch is not known to belong to the component of the extrusion"
                } else {
                    "no stored caps decide the direction"
                };
                losses.push(F3dLossCode::FeatureExtrudeOpposedNormalAssumed.note(format!(
                    "Extrude {} is read along the present normal of its sketch. The profile normal of its scope is opposite to it, and {reason} (DR-4697).",
                    source.feature
                )));
            }
            Some(stated)
        }
    }
}

/// Whether the two senses of the profile normal give different results that no
/// target states. The place of a target gives or confirms the direction of its
/// extent, or `feature.extrude-target-direction-assumed` names the assumption. It
/// does not give the side of the profile plane on which an offset start lies.
fn depends_on_normal(prologue: DesignExtrudePrologue, offset_start: bool) -> bool {
    use DesignExtrudeExtent as Form;
    match prologue.extent() {
        None
        | Some(
            Form::OneSidedDistance
            | Form::OneSidedThroughNext
            | Form::OneSidedThroughAll
            | Form::TwoSidedDistance
            | Form::TwoSidedDistanceThroughAll,
        ) => true,
        Some(Form::SymmetricDistance | Form::SymmetricThroughAll | Form::TwoSidedThroughAll) => {
            false
        }
        Some(
            Form::OneSidedToFace
            | Form::TwoSidedDistanceToFace
            | Form::TwoSidedDistanceToFaceControlOne
            | Form::TwoSidedThroughAllToFace
            | Form::TwoSidedTargetToDistanceOptionZero
            | Form::TwoSidedToTargetsOptionZero
            | Form::TwoSidedToTargetsOptionTwo
            | Form::TwoSidedToFaces,
        ) => offset_start,
    }
}
