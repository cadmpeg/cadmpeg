// SPDX-License-Identifier: Apache-2.0
//! The target word of a second side that ends at a face (f3d.md §3.1).

use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::selection::{Picks, SetSelection};
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Length;

use super::super::body::Source;
use crate::loss::F3dLossCode;
use crate::records::feature::extrude::{DesignExtrudeExtent as Form, DesignExtrudePrologue};
use crate::records::feature::scope::DesignExtrudeScope;
use crate::records::topology::construction::DesignConstructionOperandGroup;

/// Charge the nonzero target word of a second side behind a distance or
/// through-all first side, where the profile can meet the target of the side at
/// several places.
pub(super) fn charge(
    stored: &DesignExtrudeScope,
    span: Option<&Span<Length>>,
    group: Option<&DesignConstructionOperandGroup>,
    source: &Source<'_>,
    losses: &mut Vec<LossNote>,
) {
    let form = stored
        .extrude_prologue
        .and_then(DesignExtrudePrologue::extent);
    if !matches!(
        form,
        Some(
            Form::TwoSidedDistanceToFace
                | Form::TwoSidedDistanceToFaceControlOne
                | Form::TwoSidedThroughAllToFace
        )
    ) {
        return;
    }
    let Some(word) = stored
        .extrude_target_words
        .and_then(|words| words.second)
        .filter(|word| *word != 0)
    else {
        return;
    };
    let Some(Span::Between { start, .. }) = span else {
        return;
    };
    let Limit::ToGeometry { target, .. } = &**start else {
        return;
    };
    if !is_one_plane(target) || group.is_some_and(|group| source.lacks_limit(group)) {
        losses.push(F3dLossCode::FeatureExtrudeTargetWordAssumed.note(format!(
            "Extrude {} assumes that target word {word} of the second side ends the side at the selected target as word 0 does, and leaves the place unstated where the profile meets the target at several places (DR-329).",
            source.feature
        )));
    }
}

/// Whether `target` is one plane face. The profile meets it at one place.
fn is_one_plane(target: &SetSelection) -> bool {
    let (Picks::Named(members)
    | Picks::Rule {
        resolved: Some(members),
        ..
    }) = &target.picks
    else {
        return false;
    };
    let [pick] = members.as_slice() else {
        return false;
    };
    pick.witness
        .as_ref()
        .is_some_and(|witness| matches!(witness.surface, Some(InlineSurface::Plane(_))))
}
