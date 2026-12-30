// SPDX-License-Identifier: Apache-2.0
//! Targets of an older document that stores no body record
//! (`docs/formats/solidedge.md` §12.2).

use cadmpeg_core::body_count::BodyEffect;
use cadmpeg_ir::design::options::Targets;
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use super::{effects_after_first, targets_of};
use crate::feature_list::{feature_id, feature_indices, Listed};
use crate::loss::SolidEdgeLossCode;

fn unread(targets: &Targets) -> bool {
    matches!(targets, Targets::Selected(selection)
        if matches!(selection.picks, Picks::Unread) && selection.native.is_none())
}

pub(crate) fn project(listed: &[Listed], ir: &mut CadIr, losses: &mut Vec<LossNote>) {
    let Some((first, effects)) = effects_after_first(listed) else {
        return;
    };
    if effects.contains(&BodyEffect::Unknown) {
        return;
    }
    let features = feature_indices(&ir.design.features);
    let mut assumed = 0_usize;
    for entry in listed
        .iter()
        .skip(first + 1)
        .filter(|entry| entry.suppressed == Some(false))
    {
        let targets = features
            .get(&feature_id(entry.object))
            .and_then(|&index| targets_of(&mut ir.design.features[index].definition.operation))
            .filter(|targets| targets.as_ref().is_none_or(unread));
        if let Some(targets) = targets {
            *targets = Some(Targets::All);
            assumed += 1;
        }
    }
    if assumed > 0 {
        losses.push(SolidEdgeLossCode::FeatureBooleanTargetAssumed.note(format!(
            "{assumed} feature(s) take the one design body of a document that stores no body \
             record; the reader assumes that each earlier protrusion and pattern joined that body"
        )));
    }
}
