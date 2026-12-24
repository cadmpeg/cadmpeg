// SPDX-License-Identifier: Apache-2.0
//! The place where a side of an extrusion ends at a target that the profile
//! meets at several places (f3d.md §3.1).

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::selection::{Picks, SetSelection};
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Length;

use super::super::body::Source;
use crate::design::decode::scopes::extrude::place_words::settles_target_words;
use crate::design::extrude_travel::LimitGroups;
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignExtrudeScope;
use crate::records::topology::construction::DesignConstructionOperandGroup;

const NEAREST: u32 = 1;
const FARTHEST: u32 = 2;

/// State for each target of `span` whether its side ends at the farthest place.
/// The side `last` ends the span, and the sides `at_body` end at a body.
pub(super) fn state(
    stored: &DesignExtrudeScope,
    last: usize,
    at_body: [bool; 2],
    span: &mut Option<Span<Length>>,
    faces: &LimitGroups<'_>,
    source: &Source<'_>,
    losses: &mut Vec<LossNote>,
) {
    let (Some(prologue), Some(words)) = (stored.extrude_prologue, stored.extrude_target_words)
    else {
        return;
    };
    let Some(Span::Between { start, end }) = span else {
        return;
    };
    let (first, second) = if last == 0 {
        (end, start)
    } else {
        (start, end)
    };
    let settled = settles_target_words(prologue, source.scope.has_typed_references());
    let mut assumed = Vec::new();
    let lacks = |side: usize| {
        let group = faces.two_ends()[side].or_else(|| faces.end());
        group.is_some_and(|group| source.lacks_limit(group))
    };
    for (side, limit, word, known) in [
        ("first", first, words.first, !at_body[0]),
        ("second", second, words.second, false),
    ] {
        let (Limit::ToGeometry { target, far, .. }, Some(word)) = (&mut **limit, word) else {
            continue;
        };
        let farthest = word == FARTHEST;
        *far = Some(Dimension::Literal(farthest));
        let stated = settled && known && matches!(word, NEAREST | FARTHEST);
        let absent = lacks(usize::from(side == "second"));
        if !stated && (absent || !is_one_plane(target)) {
            let place = if farthest { "farthest" } else { "nearest" };
            assumed.push(format!(
                "target word {word} of the {side} side selects the {place} place"
            ));
        }
    }
    if !assumed.is_empty() {
        losses.push(F3dLossCode::FeatureExtrudeTargetWordAssumed.note(format!(
            "Extrude {} assumes that {} where the profile meets the target (DR-329).",
            source.feature,
            assumed.join(" and ")
        )));
    }
}

/// Whether a member of the target `group` is a whole-body recipe.
pub(super) fn names_a_body(
    group: Option<&DesignConstructionOperandGroup>,
    source: &Source<'_>,
) -> bool {
    group.is_some_and(|group| {
        group.members().iter().any(|member| {
            source
                .read
                .body_recipe(source.scope, member.value)
                .is_some()
        })
    })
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
