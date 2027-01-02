// SPDX-License-Identifier: Apache-2.0
//! Targets of an older document that stores no body record
//! (`docs/formats/solidedge.md` §12.2).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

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
    let Some(rest) = first.checked_add(1).and_then(|start| listed.get(start..)) else {
        return;
    };
    let features = feature_indices(&ir.design.features);
    let assumed = rest
        .iter()
        .filter(|entry| entry.suppressed == Some(false))
        .filter_map(|entry| {
            let targets = features
                .get(&feature_id(entry.object))
                .and_then(|&index| ir.design.features.get_mut(index))
                .and_then(|feature| targets_of(&mut feature.definition.operation))
                .filter(|targets| targets.as_ref().is_none_or(unread))?;
            *targets = Some(Targets::All);
            Some(())
        })
        .count();
    if assumed > 0 {
        losses.push(SolidEdgeLossCode::FeatureBooleanTargetAssumed.note(format!(
            "{assumed} feature(s) take the one design body of a document that stores no body \
             record; the reader assumes that each earlier protrusion and pattern joined that body"
        )));
    }
}
