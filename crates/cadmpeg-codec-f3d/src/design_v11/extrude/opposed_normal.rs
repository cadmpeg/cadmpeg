// SPDX-License-Identifier: Apache-2.0
//! The direction of an extrusion whose stored profile normal points against
//! its sketch, or whose walls do not confirm it.

use cadmpeg_ir::report::loss::LossNote;

use crate::design_v11::body::Source;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::extrude::opposed_normal::DesignExtrudeCapSide;
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue,
};
use cadmpeg_f3d_native::records::feature::scope::DesignExtrudeScope;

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
    let through_all_cut = stored.extrude_prologue.is_some_and(|prologue| {
        prologue.operation() == DesignExtrudeOperation::Cut
            && prologue.extent() == Some(DesignExtrudeExtent::OneSidedThroughAll)
    });
    let caps = opposed
        .caps
        .filter(|_| source.read.profile_in_own_component(source.scope));
    match caps {
        Some(DesignExtrudeCapSide::WithSketch) => Some(stated),
        Some(DesignExtrudeCapSide::AgainstSketch) if through_all_cut => {
            losses.push(F3dLossCode::FeatureExtrudeDirectionByCapsAssumed.note(format!(
                "Extrude {} runs through all to the side of its sketch on which the walls that it makes lie. Its stored direction along the sketch normal gives the other side (DR-4697).",
                source.feature
            )).with_entity(source.feature.as_str()));
            Some(!stated)
        }
        Some(DesignExtrudeCapSide::AgainstSketch) => {
            losses.push(F3dLossCode::FeatureExtrudeDirectionByCapsAssumed.note(format!(
                "Extrude {} runs to the side of its sketch on which its stored caps lie. The profile normal of its scope is opposite to the sketch normal, and its distance along the sketch normal gives the other side (DR-4697).",
                source.feature
            )).with_entity(source.feature.as_str()));
            Some(!stated)
        }
        None if through_all_cut => {
            let reason = if opposed.caps.is_some() {
                "The side of the walls that it makes is not used, because the sketch is not known to belong to the component of the extrusion"
            } else {
                "The walls that it makes do not decide its side"
            };
            let message = format!(
                "Extrude {} is read along the present normal of its sketch. {reason} (DR-4697).",
                source.feature
            );
            losses.push(
                F3dLossCode::FeatureExtrudeOpposedNormalAssumed
                    .note(message)
                    .with_entity(source.feature.as_str()),
            );
            Some(stated)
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
                )).with_entity(source.feature.as_str()));
            }
            Some(stated)
        }
    }
}

fn depends_on_normal(prologue: DesignExtrudePrologue, offset_start: bool) -> bool {
    use DesignExtrudeExtent as Form;
    match prologue.extent() {
        None
        | Some(
            Form::OneSidedDistance
            | Form::OneSidedThroughNext
            | Form::OneSidedThroughAll
            | Form::TwoSidedDistance
            | Form::TwoSidedDistanceThroughAll
            | Form::TwoSidedThroughAllDistance,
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
